// SPDX-License-Identifier: Apache-2.0
//! The supervisor (spec F10, §4): instances of service definitions, registered, started,
//! watched, restarted within their limit, stopped, and cleaned up after.
//!
//! Only the holder of the state root's lock supervises: [`Supervisor::open`] takes a reference
//! to the held lock, so a process without it can register, start and stop nothing — it does
//! not compile (D-F10-4). The supervisor is synchronous and has no thread of its own: an
//! instance that ends by itself is seen, and started again where its definition says so, when
//! [`Supervisor::tend`] is called, which `status` and `list` do first.
//!
//! On Linux a child is ended when the thread that started it ends (D-F10-40): whoever holds
//! a supervisor calls it from one thread that lives as long as the supervisor does.

use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fire_probe::SystemMemory;
use fire_state::atomic::{AtomicOptions, write_atomic};
use fire_state::{RelPath, SecretValue, StateDir, StateError, StateLock};
use fire_types::action::UnpackManifest;
use fire_types::confine::{ConfineNote, Confinement, Sandbox, firewall_rule_name, in_order};
use fire_types::ids::{KbRef, RunId};
use fire_types::kb::MemoryPool;
use fire_types::measure::SampleScope;
use fire_types::measure::{DeviceFree, LoadReport, LoadSample, ProcessSample};
use fire_types::recipe::{ArtifactRef, MultipartValue};
use fire_types::service::{
    CONTAINER_INSTANCE, CONTAINER_ROOT, ContainerRecord, NetworkUse, RecordedContainer,
};
use fire_types::service::{
    ClaimedMemory, DeviceHeld, DeviceIdentifier, DeviceKeyKind, EndedBy, ExitPhase, ExitReport,
    HeldClaim, HeldMemory, JoinedValue, PidRecord, RecordedExec, ResolvedValue, RestartMode,
    ServiceProbe, ServiceRecord, ServiceRef, ServiceScope, ServiceSpec, ServiceState,
    ServiceStatus, StartError, StartFailure, UpstreamAuth, Whole,
};
use fire_types::{ServiceId, Timestamp};

use crate::account::{self, EngineAccount, RunAs};
use crate::confine::Confine;
use crate::containers::{
    ContainerCalls, ContainerStart, Mount, ROOT_LABEL, SERVICE_LABEL, name_of, root_label,
};
use crate::launch::{Capture, Child, Exit, LaunchError, LaunchSpec, launch};
use crate::limits::Limits;
use crate::net::{self, Beyond};
use crate::probe::{FormValue, RequestBody};
use crate::program::{MANIFEST, VerifiedProgram};
use crate::reconcile::{Reconciliation, reconcile};
use crate::sample::{self, LoadMark};
use crate::sockets::{SocketOwners, SystemSockets};
use crate::{env, log, probe, record};

/// How long ends are counted for (D-F10-19).
const RESTART_WINDOW: Duration = Duration::from_secs(600);

/// Why a supervisor is open. It decides whether an instance that ends by itself is started
/// again (D-F10-19).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// A run, from its first effect to its last: nothing is restarted, because an engine that
    /// dies during a measurement must fail that measurement.
    Run,
    /// Serving: an instance is started again as its definition says, within its limit.
    Serve,
}

/// The files of a verified release, as far as a start needs them. Whoever opens a supervisor
/// holds the release and answers through F03's reader; this crate reads no release itself.
pub trait ReleaseFiles {
    /// The bytes of a file of release `release`, by its path there: the body of a probe.
    fn body(&self, release: u64, path: &str) -> io::Result<Vec<u8>>;

    /// The ids of the release's troubleshooting articles that apply to this machine and whose
    /// declared signal matches an exit code or the end of the captured output (D-F10-17).
    /// The default knows no article, which says nothing about why a process ended.
    fn fixes(&self, _release: u64, _exit_code: Option<i64>, _output_end: &str) -> Vec<KbRef> {
        Vec::new()
    }

    /// The bytes of an artifact shipped in release `release` (a pin with a file of the bundle),
    /// checked against its pin: a file a probe's form sends (spec F10, D-F10-97). The default
    /// has none, and a probe that sends one is not asked.
    fn artifact(&self, _release: u64, artifact: &str) -> io::Result<Vec<u8>> {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no artifact `{artifact}` is read here"),
        ))
    }
}

/// Where the router reaches an instance: the loopback address, a port, and the secret to
/// present when the definition takes one. Never serialised, and its secret is never shown.
#[derive(Debug, Clone)]
pub struct Upstream {
    /// The loopback port the engine listens on.
    pub port: u16,
    /// The per-start secret, to be presented as the definition's `api.auth` says. `None`: the
    /// definition takes no credential, and the engine's port is open to local programs.
    pub secret: Option<SecretValue>,
}

/// A start that succeeded.
#[derive(Debug, Clone, PartialEq)]
pub struct Started {
    /// The loopback port the engine listens on.
    pub port: u16,
    /// How many ports the engine was started on. More than one: an earlier one was taken by
    /// another program between the choice and the engine's bind, which is not a failure of the
    /// engine (D-F10-12). The caller's journal says so. A number passed over before any start,
    /// because another program answered it beyond the loopback address, is not counted: the
    /// supervisor's log says so (D-F10-110).
    pub port_attempts: u32,
    /// Whether the proof was made. `false`: the definition states none, so the instance is
    /// ready and was never proven; or the instance is external, whose answers are its own
    /// install's and prove no start of Fire's (D-F10-130).
    pub proven: bool,
    /// Whether the engine was checked not to listen beyond the loopback address. `false`: the
    /// machine has no other address to try, so the check passed without being made.
    pub loopback_checked: bool,
    /// The start, measured.
    pub load: LoadReport,
}

/// Why the supervisor did not do what it was asked.
#[derive(Debug, thiserror::Error)]
pub enum SupervisorError {
    /// No instance has the id.
    #[error("no instance `{0}` is registered")]
    Unknown(ServiceId),
    /// The move is not in the table of D-F10-18. Nothing was changed.
    #[error("an instance cannot move from `{from:?}` to `{to:?}`")]
    Move {
        /// The state it is in.
        from: ServiceState,
        /// The state that was asked for.
        to: ServiceState,
    },
    /// The instance cannot be registered as it was resolved, for a reason the list of start
    /// errors has no code for.
    #[error("the instance cannot be registered: {0}")]
    NotRegistrable(&'static str),
    /// The start failed, with one of the closed list of codes.
    #[error("the start failed: {}", .0.code.as_str())]
    Start(Box<StartFailure>),
    /// A file of the release that a probe needs could not be read.
    #[error("a file of the release could not be read")]
    Release(#[source] io::Error),
    /// The state root refused.
    #[error(transparent)]
    State(#[from] StateError),
    /// The launcher could not end a process.
    #[error(transparent)]
    Launch(#[from] LaunchError),
    /// The instance's folder could not be removed.
    #[error("the instance's folder could not be removed")]
    Folder(#[source] io::Error),
    /// The container runtime did not do what it was asked (D-F10-105).
    #[error("the container runtime did not do what it was asked: {0}")]
    Container(String),
}

impl SupervisorError {
    /// The failure of a start, when that is what this is.
    pub fn start_failure(&self) -> Option<&StartFailure> {
        match self {
            Self::Start(failure) => Some(failure),
            _ => None,
        }
    }
}

fn failure(code: StartError) -> StartFailure {
    StartFailure {
        code,
        exit: None,
        system_code: None,
        claimed_bytes: None,
        available_bytes: None,
        device: None,
        kept_bytes: None,
        short_bytes: None,
        held_bytes: None,
        detail: None,
    }
}

fn failed(code: StartError) -> SupervisorError {
    SupervisorError::Start(Box::new(failure(code)))
}

/// What runs for an instance: a process Fire started, or a container a runtime runs for it
/// (D-F10-81).
enum Process {
    /// A child of Fire's, contained by the launcher.
    Child(Child),
    /// A container, by its runtime and its name: its processes are the runtime's.
    Container {
        runtime: fire_types::ContainerRuntime,
        name: String,
    },
    /// The server of an install Fire did not make (D-F10-130): no process of Fire's, and none
    /// Fire knows. It answers on its port, and is never stopped, restarted or ended by Fire.
    External,
}

/// A process of an instance, and what was chosen for this start of it.
struct Running {
    process: Process,
    port: u16,
    secret: Option<SecretValue>,
    /// How the process is confined, as it was applied and read at its start (D-F10-70).
    /// `None`: it is not Fire's process, and Fire confined nothing of it (D-F10-130).
    confinement: Option<Confinement>,
    /// The account it runs as when that is not Fire's own (spec F19, D-F19-71).
    account: Option<String>,
}

struct Instance {
    record: ServiceRecord,
    state: ServiceState,
    since: Timestamp,
    running: Option<Running>,
    /// When it ended by itself, inside the last ten minutes.
    ends: VecDeque<Instant>,
    /// When it was started again after such an end, inside the last ten minutes.
    restarts: VecDeque<Instant>,
    /// When the next restart is due. `None`: none is.
    restart_due: Option<Instant>,
    last_exit: Option<ExitReport>,
    load: Option<LoadReport>,
    /// Why the next start begins, when it is not because a caller asked: a restart after an end.
    next_start: Option<MoveReason>,
}

/// Why an instance's state moved: the closed word of its `service` event (spec F10, D-F10-109;
/// F18, D-F18-50).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveReason {
    /// It was registered.
    Registered,
    /// A start, stop, load or unload a caller asked for began.
    Asked,
    /// It was started again after it ended by itself.
    Restart,
    /// Its ready probe passed and its proof held.
    Ready,
    /// A start ended without it ready.
    StartFailed,
    /// Its process ended without being asked.
    Ended,
    /// It ended, or its load failed, as often as its limit allows.
    RestartLimit,
    /// A stop a caller asked for ended.
    Stopped,
}

impl MoveReason {
    /// The word, as the event writes it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Registered => "registered",
            Self::Asked => "asked",
            Self::Restart => "restart",
            Self::Ready => "ready",
            Self::StartFailed => "start_failed",
            Self::Ended => "ended",
            Self::RestartLimit => "restart_limit",
            Self::Stopped => "stopped",
        }
    }
}

impl Instance {
    fn new(record: ServiceRecord) -> Self {
        Self {
            record,
            state: ServiceState::Registered,
            since: Timestamp::now(),
            running: None,
            ends: VecDeque::new(),
            restarts: VecDeque::new(),
            restart_due: None,
            last_exit: None,
            load: None,
            next_start: None,
        }
    }

    fn move_to(&mut self, to: ServiceState) -> Result<(), SupervisorError> {
        if !self.state.may_move_to(to) {
            return Err(SupervisorError::Move {
                from: self.state,
                to,
            });
        }
        self.state = to;
        self.since = Timestamp::now();
        Ok(())
    }
}

/// The supervisor of one state root. There is at most one: it needs the root's lock.
pub struct Supervisor<'a> {
    dir: &'a StateDir,
    lock: &'a StateLock,
    release: &'a dyn ReleaseFiles,
    purpose: Purpose,
    limits: Limits,
    instances: BTreeMap<ServiceId, Instance>,
    reconciled: Vec<Reconciliation>,
    memory: Box<dyn Fn() -> SystemMemory + 'a>,
    choose_port: Box<dyn FnMut() -> io::Result<u16> + 'a>,
    /// The machine's address that is not the loopback one (D-F10-50), as the checks of
    /// D-F10-16 and D-F10-110 find it.
    other_address: Box<dyn Fn() -> Option<Ipv4Addr> + 'a>,
    /// Who listens on a port: the system's own reading, or a test's (D-F10-130).
    socket_owners: Box<dyn SocketOwners + 'a>,
    devices: Option<Box<dyn DeviceReader + 'a>>,
    firewall: Box<dyn FirewallReader + 'a>,
    card_memory: Box<dyn DeviceMemoryReader + 'a>,
    card_processes: Box<dyn CardProcesses + 'a>,
    /// The way to a container runtime (D-F10-101). `None`: none was handed, and an instance
    /// that runs as a container is not started (D-F10-106).
    containers: Option<Box<dyn ContainerCalls + 'a>>,
    /// The account engines start as (spec F19, D-F19-62). `None`: a root at user scope, where
    /// no account is read and engines start as Fire's own account.
    account: Option<Box<dyn EngineAccount + 'a>>,
    /// Cleanup stays available even if we cannot establish which account may start an engine.
    scope_error: Option<io::Error>,
}

/// Each card's free memory now, by its stable id (spec F10, D-F10-76, D-F10-90). A card the
/// reader does not list is unknown; `Err` is a reading that gave nothing at all. The probe's
/// reading is the default (F02, D-F02-70); tests hand a recording fake.
pub trait DeviceMemoryReader {
    /// The free memory of every card the reader could read, in bytes.
    fn free(&self) -> Result<BTreeMap<String, u64>, String>;
}

/// The probe's own reading of the cards' free memory: the default reader.
struct ProbedCardMemory;

impl DeviceMemoryReader for ProbedCardMemory {
    fn free(&self) -> Result<BTreeMap<String, u64>, String> {
        Ok(fire_probe::os::free_gpu_memory()
            .into_iter()
            .map(|(device, bytes)| (device.to_string(), bytes))
            .collect())
    }
}

/// The processes a card lists now (spec F10, D-F10-78, D-F10-90). `None`: the card's list
/// cannot be read now — unknown, never "none" (F02, D-F02-50). The probe's reading is the
/// default (F02, D-F02-71); tests hand a recording fake.
pub trait CardProcesses {
    /// The process ids the card `device` lists.
    fn listed(&self, device: &str) -> Option<Vec<u32>>;
}

/// The probe's own reading of who uses each card: the default reader.
struct ProbedCardProcesses;

impl CardProcesses for ProbedCardProcesses {
    fn listed(&self, device: &str) -> Option<Vec<u32>> {
        fire_probe::os::gpu_process_ids()
            .into_iter()
            .find(|(id, _)| id.to_string() == device)
            .and_then(|(_, listed)| listed)
    }
}

/// How a release ended (spec F10, D-F10-78, D-F10-93).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Released {
    /// `true`: every card the claim names was seen not to list the process, or the claim names
    /// no card. `false`: a card's list could not be read, or still named the process when the
    /// wait ended — the release was completed at the end of the process, and the supervisor's
    /// log says `RELEASE_UNOBSERVED`.
    pub observed: bool,
}

/// What the system's firewall says of a rule of Fire's (spec F10, D-F10-68): the program the
/// rule named `name` blocks every outgoing connection of, `None` when there is no such rule,
/// or why it could not be read. The system's own reading is the default (Windows); tests hand
/// a recording fake. Nothing here changes a rule.
pub trait FirewallReader {
    /// The program the rule blocks, as the rule names it.
    fn rule(&self, name: &str) -> Result<Option<String>, String>;
}

/// The system's own reading of its firewall: the default reader.
struct SystemFirewall;

impl FirewallReader for SystemFirewall {
    fn rule(&self, name: &str) -> Result<Option<String>, String> {
        #[cfg(windows)]
        {
            crate::os::windows::firewall_rule(name).map_err(|error| error.to_string())
        }
        #[cfg(not(windows))]
        {
            let _ = name;
            Err("this system's firewall is not read".to_owned())
        }
    }
}

/// What the machine lists now of one kind of device identifier (spec F10, D-F10-63): each
/// device's identifier of that kind, in the order the runtime lists the devices — `None` for a
/// device that offers none. The probe's reading is the default; tests hand a recording fake.
pub trait DeviceReader {
    /// The list, or why it could not be read.
    fn list(&self, identifier: DeviceIdentifier) -> Result<Vec<Option<String>>, String>;

    /// The same list's bus addresses, in the same order — `None` for a device that reports
    /// none — or why it could not be read (D-F10-85). A reader that does not read them says so.
    fn bus_addresses(&self, identifier: DeviceIdentifier) -> Result<Vec<Option<String>>, String> {
        Err(format!(
            "this reader does not read the bus addresses of the `{}` list",
            identifier.as_str()
        ))
    }
}

/// The probe's own reading of the machine's devices: the default reader (D-F10-63).
struct ProbedDevices;

impl DeviceReader for ProbedDevices {
    fn list(&self, identifier: DeviceIdentifier) -> Result<Vec<Option<String>>, String> {
        fire_probe::gpu::device_identifiers(identifier, DEVICE_WAIT)
    }

    fn bus_addresses(&self, identifier: DeviceIdentifier) -> Result<Vec<Option<String>>, String> {
        fire_probe::gpu::device_bus_addresses(identifier, DEVICE_WAIT)
    }
}

/// How long a start waits for the machine's devices to be listed.
const DEVICE_WAIT: Duration = Duration::from_secs(10);

/// The loader variable a Vulkan position is read under and the program is started with, so that
/// both list the devices in one order (spec F10, D-F10-63; F02, D-F02-57).
pub const VULKAN_LAYERS_OFF: (&str, &str) = fire_probe::isolate::LAYERS_OFF;

/// A bus address in the probe's one form, `0000:01:00.0` in lower case, so that a record's and
/// a list's are compared as addresses and not as text (D-F10-85).
fn normal_bus_address(address: &str) -> String {
    fire_probe::gpu::normalise_pci_address(address)
}

impl<'a> Supervisor<'a> {
    /// Opens the supervisor of the state root `dir`, whose lock the caller holds.
    ///
    /// First it reconciles: every `pid.json` left behind by a Fire that did not see itself end
    /// is looked at, and the process it names is ended only if it is the one that Fire started
    /// (D-F10-21); [`Supervisor::reconciled`] says what was found. Then every instance that
    /// has a record is known again, as `registered`: nothing is running.
    pub fn open(
        dir: &'a StateDir,
        lock: &'a StateLock,
        release: &'a dyn ReleaseFiles,
        purpose: Purpose,
        limits: Limits,
    ) -> Self {
        let mut instances = BTreeMap::new();
        let mut reconciled = Vec::new();
        for record in record::registered(dir) {
            let id = record.service_id;
            if let Some(found) = reconcile(dir, lock, id, limits.kill_wait) {
                log::note(
                    &dir.path(&record::supervisor_log(id)),
                    dir.redactor(),
                    &format!(
                        "a record of process {} was left behind: {:?}",
                        found.pid, found.found
                    ),
                );
                reconciled.push(found);
            }
            instances.insert(id, Instance::new(record));
        }
        let scope = account::system_scope(dir);
        Self {
            dir,
            lock,
            release,
            purpose,
            limits,
            instances,
            reconciled,
            memory: Box::new(fire_probe::system_memory),
            choose_port: Box::new(net::free_port),
            other_address: Box::new(net::own_address),
            socket_owners: Box::new(SystemSockets),
            devices: Some(Box::new(ProbedDevices)),
            firewall: Box::new(SystemFirewall),
            card_memory: Box::new(ProbedCardMemory),
            card_processes: Box::new(ProbedCardProcesses),
            containers: None,
            account: matches!(scope, Ok(true))
                .then(|| Box::new(account::for_system_scope()) as Box<dyn EngineAccount + 'a>),
            scope_error: scope.err(),
        }
    }

    /// Starts every engine as `account`, as at system scope (spec F19, D-F19-62): the account
    /// is looked up at each start, the plan for the instance's folder carried out through it, and
    /// the child given the user and group it says. A supervisor of a system root uses the
    /// system's own account, or the one this process was given, unless handed another here.
    pub fn run_engines_as(&mut self, account: impl EngineAccount + 'a) {
        self.account = Some(Box::new(account));
    }

    /// Writes this start's secret to its file, where the definition asks for one, and says where
    /// it is: the secret alone, or after the text the definition states (D-F10-142). Only the
    /// file's owner reads it.
    fn write_key_file(
        &self,
        id: ServiceId,
        exec: &RecordedExec,
        secret: Option<&SecretValue>,
    ) -> Result<Option<RelPath>, SupervisorError> {
        let Some(secret) = secret.filter(|_| uses(exec, ServiceRef::UpstreamKeyFile)) else {
            return Ok(None);
        };
        let form = exec.key_file.as_ref();
        let before = form.map_or("", |form| form.text_before.as_str());
        let file = record::key_file(id, form);
        write_atomic(
            &self.dir.path(&file),
            format!("{before}{}", secret.expose()).as_bytes(),
            AtomicOptions { owner_only: true },
        )?;
        Ok(Some(file))
    }

    /// The user and group this start of instance `id` runs as, once the plan of D-F19-62 is
    /// carried out for its folder, and D-F19-79's for the paths `exec` hands the engine to read:
    /// `None` at user scope. An account that cannot be read or is not on the machine (D-F19-86),
    /// or an act the system refuses, refuses the start before any process exists.
    fn as_account(
        &self,
        id: ServiceId,
        exec: &RecordedExec,
        key: Option<&RelPath>,
        state: Option<&RelPath>,
    ) -> Result<(Option<RunAs>, Option<String>), SupervisorError> {
        let Some(engines) = self.account.as_deref() else {
            return Ok((None, None));
        };
        let refused = |error: &io::Error| {
            SupervisorError::Start(Box::new(StartFailure {
                system_code: error.raw_os_error().map(i64::from),
                ..failure(StartError::SpawnRefused)
            }))
        };
        let found = match engines.find() {
            Ok(found) => found,
            Err(error) => {
                self.note(
                    id,
                    &format!("the engines' account could not be read: {error}"),
                );
                return Err(refused(&error));
            }
        };
        // A root of the whole machine starts an engine as the account or not at all (spec F19,
        // D-F19-86).
        let Some(found) = found else {
            self.note(id, &format!("{}: not started", account::NO_ACCOUNT));
            return Err(refused(&account::no_account()));
        };
        // What this start hands the engine to read, wherever under the root it is: a model's
        // file is the store's, which the instance's plan does not reach (spec F19, D-F19-79).
        // Looked at before anything is done: a value that names a place Fire hands an engine
        // nothing from — the settings, a secret, a record — refuses the start, and the engine
        // is never left to find out that it cannot open it.
        let handed = match account::reads_plan(self.dir.root(), &reads(exec)) {
            Ok(handed) => handed,
            Err(read) => {
                self.note(
                    id,
                    &format!(
                        "the start names {}, which lies where Fire hands an engine nothing: \
                         it is not shared, and the start is refused",
                        read.as_str()
                    ),
                );
                return Err(SupervisorError::Start(Box::new(failure(
                    StartError::SpawnRefused,
                ))));
            }
        };
        // The folders the plan gives the account exist before it does.
        let folder = record::folder(id);
        for (_, inside) in env::System::HOST.folders() {
            self.dir.ensure_dir(self.lock, &folder.join(inside)?)?;
        }
        self.dir.ensure_dir(self.lock, &folder.join("logs")?)?;
        for act in account::plan(self.dir.root(), &folder, env::System::HOST, key, state) {
            if let Err(error) = engines.apply(self.dir.root(), &act, &found) {
                self.note(
                    id,
                    &format!("the engines' account could not be given its folders: {error}"),
                );
                return Err(refused(&error));
            }
        }
        // Then what the start hands the engine. A container is handed each of them by a mount,
        // which is the file itself and not the way to it: only the share is carried out, and
        // nothing above it is passed through.
        let mounted = exec.container.is_some();
        let handed = handed
            .into_iter()
            .filter(|act| !mounted || matches!(act, account::FolderAct::Share { .. }));
        for act in handed {
            match engines.apply(self.dir.root(), &act, &found) {
                Ok(()) => {}
                // Nothing is there to hand over: the engine says what it could not open.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    let under = act.path().strip_prefix(self.dir.root());
                    self.note(
                        id,
                        &format!(
                            "{} is not there: nothing of it is shared with the engines' account",
                            under.unwrap_or_else(|_| act.path()).display()
                        ),
                    );
                }
                Err(error) => {
                    self.note(
                        id,
                        &format!(
                            "the engines' account could not be given what the start hands the \
                             engine: {error}"
                        ),
                    );
                    return Err(refused(&error));
                }
            }
        }
        let run_as = engines.starts_as(&found);
        if run_as.is_some() {
            self.note(id, &format!("runs as {}", found.name));
        } else {
            self.note(
                id,
                &format!(
                    "the engines' account {} is not taken on this machine: started as Fire's own account",
                    found.name
                ),
            );
        }
        Ok((run_as, run_as.map(|_| found.name)))
    }

    /// The folder of the instance's own that its program may write (D-F10-122), for an
    /// instance that names it: made before the first start, its owner's alone, and left as it
    /// is — with everything in it — by every later one. `None`: the instance names none.
    fn state_folder(
        &self,
        id: ServiceId,
        exec: &RecordedExec,
    ) -> Result<Option<RelPath>, SupervisorError> {
        if !uses(exec, ServiceRef::StateDir) {
            return Ok(None);
        }
        let state = record::state_dir(id);
        let made = self.dir.ensure_dir(self.lock, &state)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&made, std::fs::Permissions::from_mode(0o700))
                .map_err(|error| StateError::io("restrict", &made, error))?;
        }
        #[cfg(not(unix))]
        let _ = made;
        Ok(Some(state))
    }

    /// Hands the supervisor its way to a container runtime (D-F10-101), which only `fire serve`
    /// and a run's executor do, on Linux (D-F10-106). Handing it reconciles at once
    /// (D-F10-105): for each runtime a registered container instance names, every container
    /// that carries this state root's label is stopped and removed, and said in
    /// [`Supervisor::reconciled`]; one of another root is never touched.
    pub fn run_containers_with(&mut self, calls: impl ContainerCalls + 'a) {
        self.containers = Some(Box::new(calls));
        self.reconcile_containers();
    }

    /// D-F10-105's reconciliation: what a Fire that did not see itself end left running.
    fn reconcile_containers(&mut self) {
        let Some(calls) = self.containers.as_deref() else {
            return;
        };
        let ours = root_label(self.dir.root());
        let mut runtimes: Vec<(fire_types::ContainerRuntime, ServiceId)> = Vec::new();
        for (id, instance) in &self.instances {
            if let Some(container) = &instance.record.spec.exec.container
                && !runtimes.iter().any(|(held, _)| *held == container.runtime)
            {
                runtimes.push((container.runtime, *id));
            }
        }
        let mut found = Vec::new();
        for (runtime, _) in runtimes {
            let Ok(names) = calls.list(runtime, &format!("{ROOT_LABEL}={ours}")) else {
                continue;
            };
            for name in names {
                // The runtime's own record of the container says whose it is: a name alone
                // never does.
                let Ok(Some(inspected)) = calls.inspect(runtime, &name) else {
                    continue;
                };
                if inspected.labels.get(ROOT_LABEL) != Some(&ours) {
                    continue;
                }
                let service = inspected
                    .labels
                    .get(SERVICE_LABEL)
                    .and_then(|id| id.parse::<ServiceId>().ok());
                let gone = calls
                    .stop(runtime, &name, self.limits.kill_wait)
                    .and_then(|()| calls.remove(runtime, &name))
                    .is_ok();
                if let Some(service) = service {
                    record::clear_container(self.dir, self.lock, service);
                    found.push(Reconciliation {
                        service_id: service,
                        pid: 0,
                        found: if gone {
                            crate::reconcile::Found::ContainerRemoved
                        } else {
                            crate::reconcile::Found::NotGone
                        },
                    });
                }
            }
        }
        for reconciliation in &found {
            self.note(
                reconciliation.service_id,
                &format!(
                    "a container of this root was left behind: {:?}",
                    reconciliation.found
                ),
            );
        }
        self.reconciled.extend(found);
    }

    /// Replaces the reading of the cards' free memory a claim on a card is checked against
    /// (D-F10-76). The default is the probe's own.
    pub fn read_card_memory_with(&mut self, reader: impl DeviceMemoryReader + 'a) {
        self.card_memory = Box::new(reader);
    }

    /// Replaces the reading of the processes each card lists, which a release waits on
    /// (D-F10-78). The default is the probe's own.
    pub fn read_card_processes_with(&mut self, reader: impl CardProcesses + 'a) {
        self.card_processes = Box::new(reader);
    }

    /// What the reconciliation found when this supervisor opened.
    pub fn reconciled(&self) -> &[Reconciliation] {
        &self.reconciled
    }

    /// Replaces the reading of system memory a claim is checked against. The default is the
    /// probe's own (`AR-F02-1`); this is for a caller that has a reason to answer otherwise,
    /// and for tests of what an unknown view does.
    pub fn read_memory_with(&mut self, reader: impl Fn() -> SystemMemory + 'a) {
        self.memory = Box::new(reader);
    }

    /// Replaces the reading of the machine's devices a start maps an instance's device through
    /// (D-F10-63). The default is the probe's own: the vendor library's UUIDs, and the Vulkan
    /// list read in a child (F02, D-F02-57). A reading that fails is `DEVICE_NOT_FOUND`:
    /// nothing is guessed.
    pub fn read_devices_with(&mut self, reader: impl DeviceReader + 'a) {
        self.devices = Some(Box::new(reader));
    }

    /// Reads the system's firewall through `reader` instead of the system's own reading
    /// (spec F10, D-F10-68).
    pub fn read_firewall_with(&mut self, reader: impl FirewallReader + 'a) {
        self.firewall = Box::new(reader);
    }

    /// The confinement of a start, with what the system's firewall says on Windows: an engine
    /// whose definition states `network: none` is kept off the network there by a rule of
    /// Fire's, which is read now — a fact, never assumed (D-F10-68).
    fn with_firewall(&self, launched: &Confinement, spec: &ServiceSpec) -> Confinement {
        let mut confinement = launched.clone();
        if !cfg!(windows) || spec.network != Some(NetworkUse::None) {
            return confinement;
        }
        let program = RelPath::new(&spec.exec.bin)
            .ok()
            .map(|program| self.dir.path(&program));
        let note = match self.firewall.rule(&firewall_rule_name(&spec.exec.bin)) {
            Ok(Some(blocked))
                if program
                    .as_ref()
                    .is_some_and(|program| crate::os::same_file(Path::new(&blocked), program)) =>
            {
                confinement.network = Sandbox::Firewall;
                None
            }
            Ok(_) => Some(ConfineNote::FirewallRuleAbsent),
            Err(_) => Some(ConfineNote::FirewallUnknown),
        };
        confinement
            .notes
            .retain(|kept| *kept != ConfineNote::FirewallRuleAbsent);
        confinement.notes.extend(note);
        confinement.notes = in_order(std::mem::take(&mut confinement.notes));
        confinement
    }

    /// The environment that names the instance's device to its program, read now (step 1a,
    /// D-F10-63). Empty when the record names no device.
    fn device_env(&self, record: &ServiceRecord) -> Result<Vec<(String, String)>, SupervisorError> {
        let Some(choice) = &record.spec.device else {
            return Ok(Vec::new());
        };
        let not_found = || failed(StartError::DeviceNotFound);
        let reader = self.devices.as_ref().ok_or_else(not_found)?;
        // A card named by its bus address is found by the address the list reports for it, and
        // only in a list whose position is handed: there is no UUID to hand (D-F10-85).
        let by_address = match choice.key_kind {
            None => false,
            Some(DeviceKeyKind::BusAddress)
                if choice.identifier == DeviceIdentifier::VulkanIndex =>
            {
                true
            }
            Some(DeviceKeyKind::BusAddress) => {
                self.note(
                    record.service_id,
                    &format!(
                        "the device {} is named by its bus address, and a `{}` selector takes \
                         its vendor's id",
                        choice.device,
                        choice.identifier.as_str()
                    ),
                );
                return Err(not_found());
            }
        };
        let read = if by_address {
            reader.bus_addresses(choice.identifier)
        } else {
            reader.list(choice.identifier)
        };
        let listed = read.map_err(|why| {
            self.note(
                record.service_id,
                &format!("the devices could not be read: {why}"),
            );
            not_found()
        })?;
        let wanted = if by_address {
            normal_bus_address(&choice.key)
        } else {
            choice.key.clone()
        };
        let position = listed
            .iter()
            .position(|key| {
                key.as_deref().is_some_and(|key| {
                    if by_address {
                        normal_bus_address(key) == wanted
                    } else {
                        key.eq_ignore_ascii_case(&wanted)
                    }
                })
            })
            .ok_or_else(|| {
                self.note(
                    record.service_id,
                    &format!(
                        "the device {} is not among the {} the machine lists now",
                        choice.device,
                        listed.len()
                    ),
                );
                not_found()
            })?;
        let mut env = Vec::new();
        match choice.identifier {
            DeviceIdentifier::Uuid => env.push((choice.env.clone(), choice.key.clone())),
            DeviceIdentifier::VulkanIndex => {
                env.push((choice.env.clone(), position.to_string()));
                env.push((
                    VULKAN_LAYERS_OFF.0.to_owned(),
                    VULKAN_LAYERS_OFF.1.to_owned(),
                ));
            }
            DeviceIdentifier::None => return Err(not_found()),
        }
        self.note(
            record.service_id,
            &format!(
                "the device {} is handed as {}={} ({}{})",
                choice.device,
                choice.env,
                env[0].1,
                choice.identifier.as_str(),
                if by_address {
                    ", found by its bus address"
                } else {
                    ""
                }
            ),
        );
        Ok(env)
    }

    /// Replaces the choice of a port. The default asks the system for a free one on the
    /// loopback address; this is for tests of a port that is taken between choice and bind.
    pub fn choose_port_with(&mut self, chooser: impl FnMut() -> io::Result<u16> + 'a) {
        self.choose_port = Box::new(chooser);
    }

    /// Reads who listens on a port through `reader` in place of the system (spec F10,
    /// D-F10-130). A seam for the tests: what ships reads the system.
    pub fn read_socket_owners_with(&mut self, reader: impl SocketOwners + 'a) {
        self.socket_owners = Box::new(reader);
    }

    /// Replaces how the machine's other address is found. The default asks the machine's own
    /// name (D-F10-50); this is for tests, which give a second loopback address in its place:
    /// a listener there raises no firewall prompt.
    pub fn other_address_with(&mut self, finder: impl Fn() -> Option<Ipv4Addr> + 'a) {
        self.other_address = Box::new(finder);
    }

    /// Step 4's port (D-F10-12, D-F10-110): the chooser's, unless a program already answers that
    /// number on the machine's other address. The engine is not started yet, so what answers
    /// there is not the engine — and step 8 would read it as the engine listening beyond the
    /// loopback address, `NOT_LOOPBACK`. Such a number is passed over for another, as many
    /// times as a taken port is tried again.
    fn port_for_start(&mut self, id: ServiceId) -> Result<u16, SupervisorError> {
        for _ in 0..self.limits.port_attempts.max(1) {
            let port = (self.choose_port)().map_err(|_| failed(StartError::PortUnavailable))?;
            match net::beyond_loopback_at((self.other_address)(), port, self.limits.ready_poll) {
                Beyond::Open(_) => self.note(
                    id,
                    &format!(
                        "port {port} is answered on the machine's other address by another \
                         program before the engine starts: another port is chosen"
                    ),
                ),
                Beyond::Closed | Beyond::NoOtherAddress => return Ok(port),
            }
        }
        Err(failed(StartError::PortUnavailable))
    }

    fn instance(&mut self, id: ServiceId) -> Result<&mut Instance, SupervisorError> {
        self.instances
            .get_mut(&id)
            .ok_or(SupervisorError::Unknown(id))
    }

    /// Moves instance `id` to `to` and writes the `service` event of the move (D-F10-109).
    fn shift(
        &mut self,
        id: ServiceId,
        to: ServiceState,
        reason: MoveReason,
    ) -> Result<(), SupervisorError> {
        let instance = self.instance(id)?;
        let from = instance.state;
        instance.move_to(to)?;
        self.moved(id, Some(from), to, reason);
        Ok(())
    }

    /// The `service` event of a move (spec F18, D-F18-50): the instance, the two states and the
    /// reason's word — no process, port or path. Written under the lock this supervisor holds; a
    /// failure to write it changes nothing of the move.
    fn moved(
        &self,
        id: ServiceId,
        from: Option<ServiceState>,
        to: ServiceState,
        reason: MoveReason,
    ) {
        let mut data = fire_types::Object::new();
        data.insert("service_id".to_owned(), serde_json::json!(id));
        if let Some(from) = from {
            data.insert("from".to_owned(), serde_json::json!(from));
        }
        data.insert("to".to_owned(), serde_json::json!(to));
        data.insert("reason".to_owned(), serde_json::json!(reason.as_str()));
        let _ = fire_telemetry::events::note(
            self.dir,
            self.lock,
            fire_types::telemetry::TelemetryEventKind::Service,
            data,
        );
    }

    fn note(&self, id: ServiceId, text: &str) {
        self.note_hiding(id, None, text);
    }

    /// [`Self::note`], of words another program may have written: `secret`, the start's own, is
    /// taken out of them first (D-F10-13).
    fn note_hiding(&self, id: ServiceId, secret: Option<&SecretValue>, text: &str) {
        let mut redactor = self.dir.redactor().clone();
        if let Some(secret) = secret {
            redactor.add_secret(secret.expose());
        }
        log::note(&self.dir.path(&record::supervisor_log(id)), &redactor, text);
    }

    // ── register and unregister ──────────────────────────────────────────────

    /// Registers an instance of a definition: a new id, its folder, and `service.json`,
    /// written once (D-F10-8, D-F10-26). Nothing is started.
    ///
    /// Refused before anything exists: a reserved environment name (`ENV_RESERVED`), no
    /// reference to the port Fire chooses (`PORT_NOT_TAKEN`), an artifact that was not turned
    /// into a path (`AR-F10-1`), the secret as an argument, a probe that still names a
    /// parameter, and no `ready` probe at all.
    pub fn register(
        &mut self,
        spec: ServiceSpec,
        run_id: RunId,
        kb_release: u64,
    ) -> Result<ServiceId, SupervisorError> {
        let id = self.reserve();
        self.register_as(id, spec, run_id, kb_release)?;
        Ok(id)
    }

    /// A new id, and nothing else: no folder, no record, no instance (`AR-F10-5`). It is for
    /// a caller that has to write down what it is about to do, with its inverse, before it
    /// does it: the id exists first, and [`Supervisor::register_as`] makes the instance.
    /// An id that is never registered leaves nothing behind.
    #[allow(clippy::unused_self)]
    pub fn reserve(&self) -> ServiceId {
        ServiceId::generate()
    }

    /// [`Supervisor::register`] under an id the caller already holds. Refused, with nothing
    /// changed, when an instance has the id: an id is one instance's for good (D-F10-26).
    pub fn register_as(
        &mut self,
        id: ServiceId,
        spec: ServiceSpec,
        run_id: RunId,
        kb_release: u64,
    ) -> Result<(), SupervisorError> {
        if self.instances.contains_key(&id) {
            return Err(SupervisorError::NotRegistrable(
                "an instance with this id is already registered",
            ));
        }
        check_spec(&spec, self.dir)?;
        let record = ServiceRecord {
            schema_version: fire_types::SCHEMA_VERSION,
            service_id: id,
            run_id,
            kb_release,
            registered: Timestamp::now(),
            spec,
        };
        record::write_service(self.dir, self.lock, &record)?;
        self.note(id, "registered");
        self.instances.insert(id, Instance::new(record));
        self.moved(id, None, ServiceState::Registered, MoveReason::Registered);
        Ok(())
    }

    /// Removes an instance and its folder whole, after stopping anything that runs (D-F10-26).
    ///
    /// An id nobody has — reserved and never registered, or already removed — succeeds and
    /// changes nothing: this is the inverse of a registration, and an inverse must tolerate
    /// an effect that never happened (`AR-F10-5`).
    pub fn unregister(&mut self, id: ServiceId) -> Result<(), SupervisorError> {
        if !self.instances.contains_key(&id) {
            return Ok(());
        }
        // An install Fire did not make is forgotten, whatever it is doing, and nothing of it is
        // touched: there is nothing of Fire's to stop first (D-F10-130).
        if self.is_external(id) {
            self.forget_running(id);
            record::remove(self.dir, self.lock, id).map_err(SupervisorError::Folder)?;
            self.instances.remove(&id);
            return Ok(());
        }
        self.stop(id)?;
        let instance = self.instance(id)?;
        if !instance.state.may_unregister() {
            return Err(SupervisorError::Move {
                from: instance.state,
                to: ServiceState::Registered,
            });
        }
        record::remove(self.dir, self.lock, id).map_err(SupervisorError::Folder)?;
        self.instances.remove(&id);
        Ok(())
    }

    // ── start ────────────────────────────────────────────────────────────────

    /// Starts an instance: the ten steps of spec §4, in order. The first that fails is the
    /// answer, and what was started is ended before the answer is given.
    ///
    /// Asked for an instance that is `degraded`, this is the explicit request that clears its
    /// count of ends. `cancel` is looked at between askings; set, the start ends with
    /// `CANCELLED`.
    pub fn start(
        &mut self,
        id: ServiceId,
        cancel: &AtomicBool,
    ) -> Result<Started, SupervisorError> {
        let instance = self.instance(id)?;
        if instance.state == ServiceState::Degraded {
            instance.ends.clear();
            instance.restarts.clear();
        }
        instance.restart_due = None;
        self.start_once(id, cancel)
    }

    /// Stops an instance and starts it again, as one request.
    pub fn restart(
        &mut self,
        id: ServiceId,
        cancel: &AtomicBool,
    ) -> Result<Started, SupervisorError> {
        self.stop(id)?;
        self.start(id, cancel)
    }

    /// Stops an instance and starts it again **once** from `spec` in place of what its
    /// record holds: a trial of a tuning (spec F06, D-F06-38; D-F10-61). The ten steps are
    /// the same, the proof included. The record is not changed, so the next start is from
    /// it again.
    ///
    /// Refused, with nothing changed, when `spec` is not of the instance's own definition,
    /// engine, slot, model and file — a trial varies how an instance is started, not what it
    /// is — or when it could not be registered.
    pub fn restart_as(
        &mut self,
        id: ServiceId,
        spec: &ServiceSpec,
        cancel: &AtomicBool,
    ) -> Result<Started, SupervisorError> {
        same_instance(&self.instance(id)?.record.spec, spec)?;
        check_spec(spec, self.dir)?;
        self.stop(id)?;
        let instance = self.instance(id)?;
        if instance.state == ServiceState::Degraded {
            instance.ends.clear();
            instance.restarts.clear();
        }
        instance.restart_due = None;
        self.start_once_as(id, Some(spec), cancel)
    }

    /// Replaces the record of an instance with `spec`, after stopping anything it runs: the
    /// configuration a tuning kept (D-F10-61). `service.json` is written whole and atomically;
    /// the caller has written down what it held before, with its inverse, first. Refused, with
    /// nothing changed, as [`Supervisor::restart_as`] refuses.
    pub fn retune(&mut self, id: ServiceId, spec: ServiceSpec) -> Result<(), SupervisorError> {
        same_instance(&self.instance(id)?.record.spec, &spec)?;
        check_spec(&spec, self.dir)?;
        self.stop(id)?;
        let mut record = self.instance(id)?.record.clone();
        record.spec = spec;
        record::write_service(self.dir, self.lock, &record)?;
        self.note(
            id,
            "its record was replaced by the configuration a tuning kept",
        );
        self.instance(id)?.record = record;
        Ok(())
    }

    fn start_once(
        &mut self,
        id: ServiceId,
        cancel: &AtomicBool,
    ) -> Result<Started, SupervisorError> {
        self.start_once_as(id, None, cancel)
    }

    fn start_once_as(
        &mut self,
        id: ServiceId,
        spec: Option<&ServiceSpec>,
        cancel: &AtomicBool,
    ) -> Result<Started, SupervisorError> {
        let reason = self
            .instance(id)?
            .next_start
            .take()
            .unwrap_or(MoveReason::Asked);
        self.shift(id, ServiceState::Starting, reason)?;
        let mut record = self.instance(id)?.record.clone();
        if let Some(spec) = spec {
            record.spec = spec.clone();
        }
        match self.run_start(&record, cancel) {
            Ok((running, started)) => {
                self.note(
                    id,
                    &format!(
                        "ready on the port of attempt {} after {} ms",
                        started.port_attempts, started.load.load_ms
                    ),
                );
                let instance = self.instance(id)?;
                instance.running = Some(running);
                instance.load = Some(started.load.clone());
                self.shift(id, ServiceState::Ready, MoveReason::Ready)?;
                Ok(started)
            }
            Err(error) => {
                record::clear_running(self.dir, self.lock, id);
                if let Some(failure) = error.start_failure() {
                    self.note(id, &format!("the start failed: {}", failure.code.as_str()));
                }
                let instance = self.instance(id)?;
                if let Some(exit) = error
                    .start_failure()
                    .and_then(|failure| failure.exit.clone())
                {
                    instance.last_exit = Some(exit);
                }
                self.shift(id, ServiceState::Exited, MoveReason::StartFailed)?;
                Err(error)
            }
        }
    }

    /// The steps of a start. On an error nothing it started is left running.
    // The ten steps of the spec's table, in the table's order and in one place: split up,
    // the order a reviewer has to check would be spread over several functions.
    #[allow(clippy::too_many_lines)]
    fn run_start(
        &mut self,
        record: &ServiceRecord,
        cancel: &AtomicBool,
    ) -> Result<(Running, Started), SupervisorError> {
        let id = record.service_id;
        if let Some(error) = &self.scope_error {
            self.note(id, &format!("{error}. Nothing was started."));
            return Err(failed(StartError::SpawnRefused));
        }
        let spec = &record.spec;
        if let Some(external) = &spec.external {
            return self.run_external(record, external.port, cancel);
        }
        if let Some(container) = &spec.exec.container {
            return self.run_container(record, container, cancel);
        }
        let limits = self.limits.clone();
        let log = record::engine_log(id);

        // 1. The program matches its manifest. Checked again before every further attempt.
        let mut program = Some(self.verify(id, &spec.exec)?);

        // 1a. The plan's device, mapped now to what the program's selector takes.
        let device_env = self.device_env(record)?;

        // 2. The machine's load, over the window just before the process exists.
        let before_mark = sample::begin(None);
        let available_before = (self.memory)().available_bytes;

        // 3. The claim fits what is free now, per pool (D-F10-76, D-F10-141).
        self.check_memory(id, spec, available_before)?;
        let cards_before = self.check_cards(id, spec)?;
        // The instances already running while this one loads (D-F10-77): never itself.
        let beside: Vec<ServiceId> = self
            .instances
            .iter()
            .filter(|(other, instance)| **other != id && instance.state == ServiceState::Ready)
            .map(|(other, _)| *other)
            .collect();
        wait_out(&before_mark, limits.load_window, cancel)?;
        let before = sample::end(&before_mark, None, (self.memory)(), limits.load_window_min);

        let mut attempt = 0;
        loop {
            attempt += 1;
            // 4. A port and a secret, for this start and no other.
            let port = self.port_for_start(id)?;
            let secret = needs_secret(spec).then(new_secret).transpose()?;
            let key_given = self.write_key_file(id, &spec.exec, secret.as_ref())?;
            let state = self.state_folder(id, &spec.exec)?;
            let places = (
                &record::key_file(id, spec.exec.key_file.as_ref()),
                &record::state_dir(id),
            );
            let (args, mut env) = render(self.dir, &spec.exec, port, secret.as_ref(), places)?;
            env.extend(device_env.iter().cloned());
            // The interpreter's own folders reach the launcher apart, checked again (D-F10-121).
            let homes = interpreter_homes(self.dir, &spec.exec)?;
            let interpreter: BTreeMap<String, String> = env
                .iter()
                .filter(|(name, _)| homes.contains(*name))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            env.retain(|name, _| !homes.contains(name));

            // 4a. At system scope, the account's folders, and its user and group for the child
            // (spec F19, D-F19-62).
            let (run_as, account_name) =
                self.as_account(id, &spec.exec, key_given.as_ref(), state.as_ref())?;

            // The secret is known to the redactor before the process exists, so that no line
            // the engine writes can carry it into a log.
            let mut scoped = self.dir.clone();
            if let Some(secret) = &secret {
                scoped.redactor_mut().add_secret(secret.expose());
            }

            // 5. The process, created already contained.
            let program = match program.take() {
                Some(program) => program,
                None => self.verify(id, &spec.exec)?,
            };
            let launching = LaunchSpec {
                args,
                env,
                interpreter,
                folder: record::folder(id),
                log: log.clone(),
                capture: Capture::Rotating {
                    rotate_bytes: limits.log_rotate_bytes,
                    files: limits.log_files,
                },
                // Off the network as the definition says, on this start's port (D-F10-65).
                confine: Confine::Engine {
                    network: spec.network,
                    port,
                },
                run_as,
            };
            let spawned_at = Timestamp::now();
            let spawned = Instant::now();
            let mut child = match launch(&scoped, self.lock, program, &launching, &limits) {
                Ok(child) => child,
                Err(error) => {
                    record::clear_running(self.dir, self.lock, id);
                    return Err(match error.start_error() {
                        Some(StartError::SpawnRefused) => {
                            SupervisorError::Start(Box::new(StartFailure {
                                system_code: error.system_code().map(i64::from),
                                ..failure(StartError::SpawnRefused)
                            }))
                        }
                        Some(code) => failed(code),
                        None => SupervisorError::Launch(error),
                    });
                }
            };
            let during_mark = sample::begin(child.sample().cpu_ms);
            // What was applied, said once per start: a fact, with what it could not be.
            let confinement = self.with_firewall(child.confinement(), spec);
            self.note(id, &format!("confinement: {}", confinement.line()));

            // 6. `pid.json`, now that the process has an id. A creation time the system did
            // not give cannot be written down as nought, so then there is no record.
            match child.started() {
                Some(started) => record::write_pid(
                    self.dir,
                    self.lock,
                    id,
                    &PidRecord {
                        pid: child.id(),
                        started,
                        exe: spec.exec.bin.clone(),
                        port,
                        fire_pid: std::process::id(),
                        at: Timestamp::now(),
                        confinement: Some(confinement.clone()),
                        account: account_name.clone(),
                    },
                )?,
                None => self.note(id, "the system gave no creation time: no pid.json is kept"),
            }

            // 7. Ready, while the process is watched.
            let bearer = bearer_of(spec, secret.as_ref());
            let ready = self.until_ready(
                &mut || child.poll().map_err(SupervisorError::Launch),
                port,
                bearer,
                record,
                cancel,
            );
            match ready {
                Ok(()) => {}
                Err(Wait::Exited(exit)) => {
                    record::clear_running(self.dir, self.lock, id);
                    if net::is_held(port) {
                        // The port was taken by another program between the choice and the
                        // bind. That is not the engine's failure, and is tried again; an end
                        // for any other reason is not, or a crash would hide behind it.
                        self.note(
                            id,
                            &format!("attempt {attempt}: the port was taken by another program"),
                        );
                        if attempt < limits.port_attempts {
                            continue;
                        }
                        return Err(failed(StartError::PortUnavailable));
                    }
                    let fixes = self.release.fixes(
                        record.kb_release,
                        exit.code,
                        &log::end_of(&self.dir.path(&log), limits.signal_scan_bytes),
                    );
                    return Err(SupervisorError::Start(Box::new(StartFailure {
                        exit: Some(exit.into_report(ExitPhase::Starting, &log, fixes)),
                        ..failure(StartError::ExitedBeforeReady)
                    })));
                }
                Err(Wait::Gave(code)) => return Err(Self::give_up(&mut child, &log, code)),
                Err(Wait::Other(error)) => {
                    let _ = child.end();
                    return Err(error);
                }
            }
            let load_ms = u64::try_from(spawned.elapsed().as_millis()).unwrap_or(u64::MAX);
            let ready_at = Timestamp::now();

            // 8. The engine listens on the loopback address and nowhere else. Verified, not
            // trusted: the address it binds is an argument a recipe's author wrote.
            let loopback_checked =
                match net::beyond_loopback_at((self.other_address)(), port, limits.ready_poll) {
                    Beyond::Open(_) => {
                        return Err(Self::give_up(&mut child, &log, StartError::NotLoopback));
                    }
                    Beyond::Closed => true,
                    Beyond::NoOtherAddress => {
                        self.note(
                            id,
                            "the machine has no other address: the loopback check passed unmade",
                        );
                        false
                    }
                };

            // 9. The proof: each probe once, a real request. On every start.
            let proving = Instant::now();
            if !self.proven(record, port, bearer)? {
                return Err(Self::give_up(&mut child, &log, StartError::ProofFailed));
            }
            let proof_ms = (!spec.proof.is_empty())
                .then(|| u64::try_from(proving.elapsed().as_millis()).unwrap_or(u64::MAX));

            // 10. The report.
            let process = child.sample();
            let memory_after = (self.memory)();
            let during = sample::end(
                &during_mark,
                process.cpu_ms,
                memory_after,
                limits.load_window_min,
            );
            let load = LoadReport {
                service_id: id,
                spawned: spawned_at,
                ready_at,
                load_ms,
                proof_ms,
                before,
                during,
                process,
                available_before_bytes: available_before,
                available_after_bytes: memory_after.available_bytes,
                beside: beside.clone(),
                cards_before: cards_before.clone(),
            };
            let started = Started {
                port,
                port_attempts: attempt,
                proven: !spec.proof.is_empty(),
                loopback_checked,
                load,
            };
            return Ok((
                Running {
                    process: Process::Child(child),
                    port,
                    secret: secret.filter(|_| spec.api.auth != UpstreamAuth::None),
                    confinement: Some(confinement),
                    account: account_name,
                },
                started,
            ));
        }
    }

    /// A start of an instance of an install Fire did not make (D-F10-130): nothing is started.
    /// Its `ready` probes are asked once each on the loopback port the scan found it answering
    /// on, and its proof, when the definition states one. Not answering is
    /// `EXTERNAL_NOT_RUNNING`: Fire does not start it, and does not wait for it.
    fn run_external(
        &mut self,
        record: &ServiceRecord,
        port: u16,
        cancel: &AtomicBool,
    ) -> Result<(Running, Started), SupervisorError> {
        let id = record.service_id;
        let spec = &record.spec;
        // Who listens on the port, before anything is asked of it: only the install's owner
        // is sent a request (D-F10-130).
        if let Err(code) = self.its_owner_listens(spec, port) {
            if code == StartError::ExternalNotItsOwner {
                self.note(id, &self.not_its_owner(spec, port));
            }
            return Err(failed(code));
        }
        let before_mark = sample::begin(None);
        let available_before = (self.memory)().available_bytes;
        let before = sample::end(
            &before_mark,
            None,
            (self.memory)(),
            self.limits.load_window_min,
        );
        let asked_at = Timestamp::now();
        let asking = Instant::now();
        for ready in &spec.ready {
            if cancel.load(Ordering::Relaxed) {
                return Err(failed(StartError::Cancelled));
            }
            let body = self.body_of(record, ready)?;
            let answered = probe::ask(
                port,
                ready,
                None,
                &body,
                (self.limits.ready_poll, self.limits.ready_ask),
                self.limits.probe_body_bytes,
            );
            if !answered {
                self.note(
                    id,
                    "not installed by Fire, and it does not answer: Fire does not start it",
                );
                return Err(failed(StartError::ExternalNotRunning));
            }
        }
        let load_ms = u64::try_from(asking.elapsed().as_millis()).unwrap_or(u64::MAX);
        let ready_at = Timestamp::now();
        let proving = Instant::now();
        if !self.proven(record, port, None)? {
            return Err(failed(StartError::ProofFailed));
        }
        let proof_ms = (!spec.proof.is_empty())
            .then(|| u64::try_from(proving.elapsed().as_millis()).unwrap_or(u64::MAX));
        let memory_after = (self.memory)();
        let during_mark = sample::begin(None);
        let during = sample::end(
            &during_mark,
            None,
            memory_after,
            self.limits.load_window_min,
        );
        self.note(
            id,
            "not installed by Fire: it answers, and Fire never starts, stops or updates it",
        );
        let load = LoadReport {
            service_id: id,
            spawned: asked_at,
            ready_at,
            load_ms,
            proof_ms,
            before,
            during,
            process: external_sample(),
            available_before_bytes: available_before,
            available_after_bytes: memory_after.available_bytes,
            beside: Vec::new(),
            cards_before: Vec::new(),
        };
        Ok((
            Running {
                process: Process::External,
                port,
                // It takes no credential of Fire's: the install's own state (D-F10-130).
                secret: None,
                confinement: None,
                account: None,
            },
            Started {
                port,
                port_attempts: 0,
                // Its proof, when the definition states one, was asked and held, and it is still
                // the install's own answer: a program Fire did not start proves no start of
                // Fire's, so it is never shown as a proven start (D-F10-130).
                proven: false,
                loopback_checked: false,
                load,
            },
        ))
    }

    /// The steps of a start for an instance that runs as a container (D-F10-103). On an error
    /// nothing it started is left running: the container is stopped and removed first.
    #[allow(clippy::too_many_lines)]
    fn run_container(
        &mut self,
        record: &ServiceRecord,
        container: &RecordedContainer,
        cancel: &AtomicBool,
    ) -> Result<(Running, Started), SupervisorError> {
        let id = record.service_id;
        let spec = &record.spec;
        let runtime = container.runtime;
        if self.containers.is_none() {
            // Handed on Linux only (D-F10-106).
            self.note(
                id,
                "no way to a container runtime was handed to this supervisor",
            );
            return Err(failed(StartError::LifecycleNotBuilt));
        }

        // 1. The image the runtime holds is the one pinned; a start never pulls (F04, D-F04-87).
        let pinned = container
            .reference
            .split_once('@')
            .map(|(_, digest)| digest.to_owned());
        let held = self.calls().holds(runtime, &container.reference);
        match held {
            Ok(Some(digest)) if Some(&digest) == pinned.as_ref() => {}
            Ok(found) => {
                self.note(
                    id,
                    &format!(
                        "the runtime holds {} for the image, not the pinned one",
                        found.as_deref().unwrap_or("nothing")
                    ),
                );
                return Err(failed(StartError::ManifestMismatch));
            }
            Err(why) => {
                self.note(
                    id,
                    &format!("the runtime could not say what it holds: {why}"),
                );
                return Err(failed(StartError::ManifestMismatch));
            }
        }

        // 1a. The plan's device, mapped now to what the selector takes.
        let device_env = self.device_env(record)?;

        // 2. and 3. The machine's load before, and the claim against what is free now.
        let before_mark = sample::begin(None);
        let available_before = (self.memory)().available_bytes;
        self.check_memory(id, spec, available_before)?;
        let cards_before = self.check_cards(id, spec)?;
        let beside: Vec<ServiceId> = self
            .instances
            .iter()
            .filter(|(other, instance)| **other != id && instance.state == ServiceState::Ready)
            .map(|(other, _)| *other)
            .collect();
        wait_out(&before_mark, self.limits.load_window, cancel)?;
        let before = sample::end(
            &before_mark,
            None,
            (self.memory)(),
            self.limits.load_window_min,
        );

        // 4. A loopback port, and the secret in its file.
        let port = self.port_for_start(id)?;
        let secret = needs_secret(spec).then(new_secret).transpose()?;
        let key_given = self.write_key_file(id, &spec.exec, secret.as_ref())?;
        let state = self.state_folder(id, &spec.exec)?;
        let Inside {
            args,
            mut env,
            secrets,
            mounts,
        } = render_inside(self.dir, id, &spec.exec, container.port, secret.as_ref())?;
        env.extend(device_env.iter().cloned());

        // 4a. At system scope, the account's folders, and its ids for the container's process,
        // which then keeps its home in the account's own folder (spec F19, D-F19-70).
        let (run_as, account_name) =
            match self.as_account(id, &spec.exec, key_given.as_ref(), state.as_ref()) {
                Ok(found) => found,
                Err(error) => {
                    record::clear_running(self.dir, self.lock, id);
                    return Err(error);
                }
            };
        let user = run_as.map(|run_as| format!("{}:{}", run_as.uid, run_as.gid));
        let groups = run_as.map(|run_as| run_as.group_ids()).unwrap_or_default();
        // A definition may not name `HOME` (D-F10-33), so it is never overridden here.
        if user.is_some() {
            env.insert(
                HOME.to_owned(),
                format!("{CONTAINER_ROOT}/{CONTAINER_INSTANCE}/{}", home_folder()),
            );
        }

        // 5. The container, after one of the same name this root left behind.
        let name = name_of(id);
        let ours = root_label(self.dir.root());
        if let Ok(Some(found)) = self.calls().inspect(runtime, &name) {
            if found.labels.get(ROOT_LABEL) != Some(&ours) {
                self.note(
                    id,
                    "a container of its name is there and is not this root's",
                );
                record::clear_running(self.dir, self.lock, id);
                return Err(failed(StartError::SpawnRefused));
            }
            let _ = self.calls().remove(runtime, &name);
        }
        let start = ContainerStart {
            name: name.clone(),
            labels: [
                (ROOT_LABEL.to_owned(), ours),
                (SERVICE_LABEL.to_owned(), id.to_string()),
            ]
            .into_iter()
            .collect(),
            reference: container.reference.clone(),
            publish: (port, container.port),
            mounts,
            gpus: container.gpus,
            shm_mib: container.shm_mib,
            env,
            secrets,
            args,
            user,
            groups,
        };
        let spawned_at = Timestamp::now();
        let spawned = Instant::now();
        if let Err(why) = self.calls().start(runtime, &start) {
            self.note_hiding(
                id,
                secret.as_ref(),
                &format!("the runtime did not start it: {why}"),
            );
            record::clear_running(self.dir, self.lock, id);
            return Err(failed(StartError::SpawnRefused));
        }
        let during_mark = sample::begin(None);
        let confinement = fire_types::confine::expected(
            fire_types::profile::OsFamily::Linux,
            fire_types::confine::Launched::Container,
            spec.network,
            false,
        );
        self.note(id, &format!("confinement: {}", confinement.line()));

        let started = self.container_ready(
            record,
            container,
            (&name, port, spawned, account_name.as_deref()),
            secret.as_ref(),
            cancel,
        );
        let (proof_ms, ready_at, load_ms, loopback_checked) = match started {
            Ok(done) => done,
            Err(error) => {
                let _ = self.calls().stop(
                    runtime,
                    &name,
                    Duration::from_secs(u64::from(spec.stop.grace_s)),
                );
                let _ = self.calls().remove(runtime, &name);
                record::clear_container(self.dir, self.lock, id);
                return Err(error);
            }
        };

        // 10. The report: a container's processes are the runtime's, and none is read.
        let process = container_sample();
        let memory_after = (self.memory)();
        let during = sample::end(
            &during_mark,
            None,
            memory_after,
            self.limits.load_window_min,
        );
        let load = LoadReport {
            service_id: id,
            spawned: spawned_at,
            ready_at,
            load_ms,
            proof_ms,
            before,
            during,
            process,
            available_before_bytes: available_before,
            available_after_bytes: memory_after.available_bytes,
            beside,
            cards_before,
        };
        Ok((
            Running {
                process: Process::Container { runtime, name },
                port,
                secret: secret.filter(|_| spec.api.auth != UpstreamAuth::None),
                confinement: Some(confinement),
                account: account_name,
            },
            Started {
                port,
                port_attempts: 1,
                proven: !spec.proof.is_empty(),
                loopback_checked,
                load,
            },
        ))
    }

    /// Steps 6 to 9 of a container's start (D-F10-103): its record, ready while the runtime
    /// says it runs, the loopback check and the proof. Answers the proof's time, when it was
    /// ready, how long the load took and whether the loopback check was made.
    fn container_ready(
        &self,
        record: &ServiceRecord,
        container: &RecordedContainer,
        (name, port, spawned, account): (&str, u16, Instant, Option<&str>),
        secret: Option<&SecretValue>,
        cancel: &AtomicBool,
    ) -> Result<(Option<u64>, Timestamp, u64, bool), SupervisorError> {
        let id = record.service_id;
        let spec = &record.spec;
        let runtime = container.runtime;

        // 6. `container.json`, from what the runtime reports of the container it started.
        let inspected = match self.calls().inspect(runtime, name) {
            Ok(Some(inspected)) if inspected.running => inspected,
            _ => {
                return Err(SupervisorError::Start(Box::new(StartFailure {
                    exit: Some(container_ended().into_report(
                        ExitPhase::Starting,
                        &record::engine_log(id),
                        Vec::new(),
                    )),
                    ..failure(StartError::ExitedBeforeReady)
                })));
            }
        };
        record::write_container(
            self.dir,
            self.lock,
            id,
            &ContainerRecord {
                name: name.to_owned(),
                image: container.image.clone(),
                digest: inspected.image_digest.clone().unwrap_or_else(|| {
                    container
                        .reference
                        .split_once('@')
                        .map(|(_, digest)| digest.to_owned())
                        .unwrap_or_default()
                }),
                started: inspected.started.clone().unwrap_or_default(),
                port,
                fire_pid: std::process::id(),
                at: Timestamp::now(),
                confinement: None,
                account: account.map(str::to_owned),
            },
        )?;

        // 7. Ready, while the runtime says it runs.
        let bearer = bearer_of(spec, secret);
        let calls = self.calls();
        let ready = self.until_ready(
            &mut || match calls.inspect(runtime, name) {
                Ok(Some(found)) if found.running => Ok(None),
                Ok(_) => Ok(Some(container_ended())),
                // A runtime that does not answer now has not said the container ended: the
                // probe's own time bounds the wait.
                Err(_) => Ok(None),
            },
            port,
            bearer,
            record,
            cancel,
        );
        match ready {
            Ok(()) => {}
            Err(Wait::Exited(exit)) => {
                return Err(SupervisorError::Start(Box::new(StartFailure {
                    exit: Some(exit.into_report(
                        ExitPhase::Starting,
                        &record::engine_log(id),
                        Vec::new(),
                    )),
                    ..failure(StartError::ExitedBeforeReady)
                })));
            }
            Err(Wait::Gave(code)) => return Err(failed(code)),
            Err(Wait::Other(error)) => return Err(error),
        }
        let load_ms = u64::try_from(spawned.elapsed().as_millis()).unwrap_or(u64::MAX);
        let ready_at = Timestamp::now();

        // 8. Published on the loopback address and nowhere else.
        let loopback_checked =
            match net::beyond_loopback_at((self.other_address)(), port, self.limits.ready_poll) {
                Beyond::Open(_) => return Err(failed(StartError::NotLoopback)),
                Beyond::Closed => true,
                Beyond::NoOtherAddress => {
                    self.note(
                        id,
                        "the machine has no other address: the loopback check passed unmade",
                    );
                    false
                }
            };

        // 9. The proof.
        let proving = Instant::now();
        if !self.proven(record, port, bearer)? {
            return Err(failed(StartError::ProofFailed));
        }
        let proof_ms = (!spec.proof.is_empty())
            .then(|| u64::try_from(proving.elapsed().as_millis()).unwrap_or(u64::MAX));
        Ok((proof_ms, ready_at, load_ms, loopback_checked))
    }

    /// The way to a container runtime. Only called once a start found one.
    fn calls(&self) -> &dyn ContainerCalls {
        self.containers
            .as_deref()
            .unwrap_or_else(|| unreachable!("a container's start checks for its runtime first"))
    }

    /// Step 3 for the claim's parts in main memory and in memory a graphics processor shares with
    /// it (D-F10-76): together they fit what the system says is available now, less what the
    /// claim says has to stay available (D-F10-141). An unknown view is neither enough nor too
    /// little: the start goes on, and the report says the view was unknown.
    fn check_memory(
        &self,
        id: ServiceId,
        spec: &ServiceSpec,
        available: Option<u64>,
    ) -> Result<(), SupervisorError> {
        let (Some(claimed), Some(available)) = (claimed_system_bytes(spec), available) else {
            return Ok(());
        };
        let floor = system_parts(spec)
            .filter_map(|part| part.floor)
            .max_by_key(|floor| floor.kept(available));
        let kept = floor.map_or(0, |floor| floor.kept(available));
        if claimed <= available.saturating_sub(kept) {
            return Ok(());
        }
        let mut refused = StartFailure {
            claimed_bytes: Some(claimed),
            available_bytes: Some(available),
            ..failure(StartError::MemoryNotAvailable)
        };
        if let Some(floor) = floor {
            refused.kept_bytes = Some(kept);
            refused.short_bytes = Some(floor.short(claimed, available));
            refused.held_bytes = Some(self.held_in_system_memory(id));
        }
        if let Some(said) = refused.what_to_free() {
            self.note(id, &said);
        }
        Err(SupervisorError::Start(Box::new(refused)))
    }

    /// What every other instance that is starting, ready or stopping claims of main memory and
    /// of memory a graphics processor shares with it.
    fn held_in_system_memory(&self, id: ServiceId) -> u64 {
        self.instances
            .iter()
            .filter(|(other, instance)| {
                let holds = matches!(
                    instance.state,
                    ServiceState::Starting | ServiceState::Ready | ServiceState::Stopping
                );
                **other != id && holds
            })
            .filter_map(|(_, instance)| claimed_system_bytes(&instance.record.spec))
            .fold(0, u64::saturating_add)
    }

    /// Step 3 for the claim's cards (D-F10-76, D-F10-91): each card's part is compared with the
    /// free memory the reader gives for it now. A card the reader does not list, or a reader
    /// that fails, is unknown for that card, and the start goes on. Returns what was read, in
    /// the claim's order, for the report.
    fn check_cards(
        &self,
        id: ServiceId,
        spec: &ServiceSpec,
    ) -> Result<Vec<DeviceFree>, SupervisorError> {
        let parts = card_parts(spec);
        if parts.is_empty() {
            return Ok(Vec::new());
        }
        let free = self.card_memory.free().unwrap_or_else(|why| {
            self.note(
                id,
                &format!("the cards' free memory could not be read: {why}"),
            );
            BTreeMap::new()
        });
        let read: Vec<DeviceFree> = parts
            .iter()
            .map(|(device, _)| DeviceFree {
                device: device.clone(),
                free_bytes: free.get(device).copied(),
            })
            .collect();
        for ((device, claimed), seen) in parts.iter().zip(&read) {
            match seen.free_bytes {
                Some(available) if *claimed > available => {
                    return Err(SupervisorError::Start(Box::new(StartFailure {
                        claimed_bytes: Some(*claimed),
                        available_bytes: Some(available),
                        device: Some(device.clone()),
                        ..failure(StartError::MemoryNotAvailable)
                    })));
                }
                Some(_) => {}
                None => self.note(
                    id,
                    &format!("the free memory of {device} is unknown: the start goes on"),
                ),
            }
        }
        Ok(read)
    }

    /// Ends a process that ran and was not usable, and gives the start's answer.
    fn give_up(child: &mut Child, log: &RelPath, code: StartError) -> SupervisorError {
        let exit = match child.end() {
            Ok(exit) => exit,
            Err(error) => return SupervisorError::Launch(error),
        };
        SupervisorError::Start(Box::new(StartFailure {
            // Carried so that the status can say how the process ended; for these codes it is
            // Fire that ended it.
            exit: Some(exit.into_report(ExitPhase::Starting, log, Vec::new())),
            ..failure(code)
        }))
    }

    /// The program of an instance, checked against the manifest of the folder it was unpacked
    /// into: the nearest folder above it that holds one. A refusal says which file and how, in
    /// the instance's log and in the failure (D-F10-129).
    fn verify(
        &self,
        id: ServiceId,
        exec: &RecordedExec,
    ) -> Result<VerifiedProgram, SupervisorError> {
        let mismatch = || failed(StartError::ManifestMismatch);
        let said = |error: &crate::program::VerifyError| {
            let detail = error.to_string();
            self.note(
                id,
                &format!("the program is not what was unpacked: {detail}"),
            );
            SupervisorError::Start(Box::new(StartFailure {
                detail: Some(detail),
                ..failure(StartError::ManifestMismatch)
            }))
        };
        let bin = RelPath::new(&exec.bin).map_err(|_| mismatch())?;
        let mut folder = bin.as_str();
        while let Some((above, _)) = folder.rsplit_once('/') {
            folder = above;
            let unpacked = RelPath::new(folder).map_err(|_| mismatch())?;
            let Ok(Some(manifest)) = self
                .dir
                .read_json::<UnpackManifest>(&unpacked.join(MANIFEST).map_err(|_| mismatch())?)
            else {
                continue;
            };
            let program = &bin.as_str()[folder.len() + 1..];
            let verified = VerifiedProgram::verify(self.dir, &unpacked, &manifest, program)
                .map_err(|error| said(&error))?;
            self.handed(id, exec)?;
            return Ok(verified);
        }
        // No manifest accounts for the program: it is not one that was unpacked.
        Err(mismatch())
    }

    /// Every file an instance is handed — an argument or an environment value of its record
    /// that is a path, whole or after a prefix — that an unpack's manifest accounts for, checked
    /// against that manifest as the program is, before every start (spec F10, D-F10-120). So a
    /// script an interpreter is given cannot change between its unpack and a start without the
    /// start saying so. A folder, a path that names nothing yet, and a file no manifest above it
    /// accounts for — a stored file, a file of the instance's own folder — are handed over as
    /// before. A refusal is `MANIFEST_MISMATCH`, and says which file and how (D-F10-129).
    fn handed(&self, id: ServiceId, exec: &RecordedExec) -> Result<(), SupervisorError> {
        for value in exec.args.iter().chain(exec.env.values()) {
            let (_, Whole::Path(path)) = value.split() else {
                continue;
            };
            let Ok(file) = RelPath::new(path) else {
                continue;
            };
            // A folder is never compared with anything, and a path that names nothing is the
            // engine's to report. A link is: it may stand where the manifest lists a file.
            match std::fs::symlink_metadata(self.dir.path(&file)) {
                Ok(found) if !found.is_dir() => {}
                _ => continue,
            }
            let Some((folder, inside, manifest)) = crate::program::manifest_above(self.dir, path)
            else {
                continue;
            };
            if let Err(error) = crate::program::verify_file(self.dir, &folder, &manifest, &inside) {
                let detail = error.to_string();
                self.note(
                    id,
                    &format!("a file the instance is handed is not what was unpacked: {detail}"),
                );
                return Err(SupervisorError::Start(Box::new(StartFailure {
                    detail: Some(detail),
                    ..failure(StartError::ManifestMismatch)
                })));
            }
        }
        Ok(())
    }

    /// What a probe sends: a file of the release, read as JSON; a form, each part a written
    /// value, the bytes of an artifact the release ships (D-F10-97) or the text of a file of
    /// the release (D-F10-107); or nothing.
    fn body_of(
        &self,
        record: &ServiceRecord,
        probe: &ServiceProbe,
    ) -> Result<RequestBody, SupervisorError> {
        if let Some(parts) = &probe.http.multipart {
            let mut form = Vec::with_capacity(parts.len());
            for (name, value) in parts {
                let value = match value {
                    MultipartValue::Written(written) => FormValue::written(written),
                    MultipartValue::Artifact(sent) => {
                        // A recipe names a form's artifact by its pin, never through a parameter
                        // (spec F04's check refuses that).
                        let ArtifactRef::Id(id) = &sent.artifact else {
                            return Err(SupervisorError::Release(io::Error::new(
                                io::ErrorKind::NotFound,
                                "a form's artifact is named through a parameter",
                            )));
                        };
                        FormValue::File {
                            name: id.as_str().to_owned(),
                            bytes: self
                                .release
                                .artifact(record.kb_release, id.as_str())
                                .map_err(SupervisorError::Release)?,
                        }
                    }
                    // The text of a file of the release, as it is: a plain field (D-F10-107).
                    MultipartValue::Text(text) => {
                        let bytes = self
                            .release
                            .body(record.kb_release, &text.text_ref)
                            .map_err(SupervisorError::Release)?;
                        FormValue::Text(String::from_utf8(bytes).map_err(|_| {
                            SupervisorError::Release(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "a file a form sends as a field is not UTF-8 text",
                            ))
                        })?)
                    }
                };
                form.push((name.clone(), value));
            }
            return Ok(probe::form(&form));
        }
        match &probe.http.body_ref {
            Some(path) => self
                .release
                .body(record.kb_release, path)
                .map(RequestBody::json)
                .map_err(SupervisorError::Release),
            None => Ok(RequestBody::default()),
        }
    }

    /// Asks each `ready` probe until it holds or its time is up, looking at the process
    /// between two askings: one that has ended ends the wait at that moment, not at the
    /// timeout (D-F10-15).
    fn until_ready(
        &self,
        ended: &mut dyn FnMut() -> Result<Option<Exit>, SupervisorError>,
        port: u16,
        bearer: Option<&str>,
        record: &ServiceRecord,
        cancel: &AtomicBool,
    ) -> Result<(), Wait> {
        for ready in &record.spec.ready {
            let body = self.body_of(record, ready).map_err(Wait::Other)?;
            let deadline = Instant::now() + Duration::from_secs(u64::from(ready.timeout_s));
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(Wait::Gave(StartError::Cancelled));
                }
                match ended() {
                    Ok(None) => {}
                    Ok(Some(exit)) => return Err(Wait::Exited(exit)),
                    Err(error) => return Err(Wait::Other(error)),
                }
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(Wait::Gave(StartError::ReadyTimeout));
                }
                // A refused connection, an answer that does not come, and an answer that is
                // not the expected one are all "not yet".
                if probe::ask(
                    port,
                    ready,
                    bearer,
                    &body,
                    (
                        self.limits.ready_poll.min(left),
                        self.limits.ready_ask.min(left),
                    ),
                    self.limits.probe_body_bytes,
                ) {
                    break;
                }
                std::thread::sleep(self.limits.ready_poll.min(left));
            }
        }
        Ok(())
    }

    /// Step 9: each `proof` probe once, a real request (D-F10-15). `false`: one did not hold.
    fn proven(
        &self,
        record: &ServiceRecord,
        port: u16,
        bearer: Option<&str>,
    ) -> Result<bool, SupervisorError> {
        for proof in &record.spec.proof {
            let body = self.body_of(record, proof)?;
            let held = probe::ask(
                port,
                proof,
                bearer,
                &body,
                (
                    self.limits.ready_poll.max(Duration::from_secs(1)),
                    Duration::from_secs(u64::from(proof.timeout_s)),
                ),
                self.limits.probe_body_bytes,
            );
            if !held {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // ── stop ─────────────────────────────────────────────────────────────────

    /// Stops an instance (D-F10-20): it is asked to end, given its grace, ended for certain,
    /// and waited for until the system reports it gone; `pid.json` and the secret's file are
    /// removed. Stopping an instance that has no process changes nothing.
    pub fn stop(&mut self, id: ServiceId) -> Result<(), SupervisorError> {
        // Fire never stops what it did not install (D-F10-130).
        if self.is_external(id) {
            return Err(failed(StartError::ExternalNotFires));
        }
        let instance = self.instance(id)?;
        instance.restart_due = None;
        let Some(mut running) = instance.running.take() else {
            return Ok(());
        };
        let policy = instance.record.spec.stop;
        // A previous stop may have timed out with the handle still here. Finish that
        // stop without making an illegal stopping -> stopping move or asking twice.
        let retry = instance.state == ServiceState::Stopping;
        if !retry && let Err(error) = self.shift(id, ServiceState::Stopping, MoveReason::Asked) {
            // Not moved: the handle stays where it was.
            if let Some(instance) = self.instances.get_mut(&id) {
                instance.running = Some(running);
            }
            return Err(error);
        }
        let grace = Duration::from_secs(u64::from(policy.grace_s));
        let stopped = match &mut running.process {
            Process::Child(child) if retry => child.end().map_err(SupervisorError::Launch),
            Process::Child(child) => child
                .stop(policy.signal, grace)
                .map_err(SupervisorError::Launch),
            // Asked of its runtime, and removed: its name is free for the next start
            // (D-F10-105).
            Process::Container { runtime, name } => {
                let (runtime, name) = (*runtime, name.clone());
                let gone = self
                    .containers
                    .as_deref()
                    .ok_or_else(|| "no way to its runtime".to_owned())
                    .and_then(|calls| {
                        calls
                            .stop(runtime, &name, grace)
                            .and_then(|()| calls.remove(runtime, &name))
                    });
                match gone {
                    Ok(()) => {
                        record::clear_container(self.dir, self.lock, id);
                        Ok(Exit {
                            at: Timestamp::now(),
                            code: None,
                            signal: None,
                            by: EndedBy::Fire,
                        })
                    }
                    Err(why) => {
                        self.note(id, &format!("its runtime did not stop it: {why}"));
                        Err(SupervisorError::Container(why))
                    }
                }
            }
            // Refused above: never reached for what Fire did not install.
            Process::External => Err(failed(StartError::ExternalNotFires)),
        };
        match stopped {
            Ok(exit) => self.stopped(id, exit),
            Err(error) => {
                // Not gone, as far as the system says: the handle is kept, so that the stop
                // can be made again and so that dropping it tries once more.
                self.instance(id)?.running = Some(running);
                Err(error)
            }
        }
    }

    /// The stop finished, either in the original call or when the watcher saw the late exit.
    fn stopped(&mut self, id: ServiceId, exit: Exit) -> Result<(), SupervisorError> {
        record::clear_running(self.dir, self.lock, id);
        let log = record::engine_log(id);
        self.instance(id)?.last_exit =
            Some(exit.into_report(ExitPhase::Stopping, &log, Vec::new()));
        self.shift(id, ServiceState::Stopped, MoveReason::Stopped)?;
        self.note(id, "stopped");
        Ok(())
    }

    /// Starts an instance F11's manager asked to load (D-F10-94): [`Supervisor::start`], and on
    /// a failure the end is counted against the instance's limit, without a pause and without
    /// a restart — the next load is asked for by the next request. At the limit it is
    /// `degraded`. A limit the definition does not state is one failure.
    pub fn load(&mut self, id: ServiceId, cancel: &AtomicBool) -> Result<Started, SupervisorError> {
        let started = self.start(id, cancel);
        if started.is_err() {
            self.count_failed_load(id);
        }
        started
    }

    fn count_failed_load(&mut self, id: ServiceId) {
        let Some(instance) = self.instances.get_mut(&id) else {
            return;
        };
        let now = Instant::now();
        instance.ends.push_back(now);
        instance
            .ends
            .retain(|at| now.duration_since(*at) <= RESTART_WINDOW);
        instance.restart_due = None;
        let limit = instance.record.spec.restart.max_in_10_min.unwrap_or(1);
        let ends = u32::try_from(instance.ends.len()).unwrap_or(u32::MAX);
        if ends >= limit
            && self
                .shift(id, ServiceState::Degraded, MoveReason::RestartLimit)
                .is_ok()
        {
            self.note(id, "degraded: its load failed as often as its limit allows");
        }
    }

    /// Stops an instance F11's manager asked to unload, and waits for its release (D-F10-78,
    /// D-F10-93): when its claim names a card, until no card of the claim lists the process
    /// that ran — read every `release_poll`, for at most `release_wait`. A card whose list
    /// cannot be read, or a wait that ends first, completes the release at the end of the
    /// process, with `RELEASE_UNOBSERVED` in the supervisor's log: Fire does not claim to have
    /// seen what it could not.
    pub fn unload(&mut self, id: ServiceId) -> Result<Released, SupervisorError> {
        let instance = self.instance(id)?;
        let pid = instance
            .running
            .as_ref()
            .map(|running| match &running.process {
                Process::Child(child) => Some(child.id()),
                Process::Container { .. } | Process::External => None,
            });
        let cards: Vec<String> = card_parts(&instance.record.spec)
            .into_iter()
            .map(|(device, _)| device)
            .collect();
        self.stop(id)?;
        // A container's processes are the runtime's, and Fire knows none of their ids: what a
        // card lists cannot be told apart, and that is said (D-F10-105).
        if pid == Some(None) && !cards.is_empty() {
            self.note(
                id,
                "RELEASE_UNOBSERVED: a container's processes are its runtime's, which Fire knows                  no id of",
            );
            return Ok(Released { observed: false });
        }
        let pid = pid.flatten();
        let Some(pid) = pid.filter(|_| !cards.is_empty()) else {
            return Ok(Released { observed: true });
        };
        let until = Instant::now() + self.limits.release_wait;
        loop {
            let mut unreadable = false;
            let mut listed = false;
            for card in &cards {
                match self.card_processes.listed(card) {
                    None => unreadable = true,
                    Some(pids) => listed |= pids.contains(&pid),
                }
            }
            if !unreadable && !listed {
                self.note(id, "released: no card of its claim lists its process");
                return Ok(Released { observed: true });
            }
            let left = until.saturating_duration_since(Instant::now());
            if unreadable || left.is_zero() {
                self.note(
                    id,
                    if unreadable {
                        "RELEASE_UNOBSERVED: a card's list of processes could not be read"
                    } else {
                        "RELEASE_UNOBSERVED: a card still listed the process when the wait ended"
                    },
                );
                return Ok(Released { observed: false });
            }
            std::thread::sleep(self.limits.release_poll.min(left));
        }
    }

    /// What the instances hold (D-F10-77, D-F10-92): per device a claim names, the parts of
    /// every instance that is `starting`, `ready` or `stopping`, in the order the instances
    /// were registered; those whose record claims nothing are `unclaimed`. The supervisor does
    /// not decide whether a load fits: that is F11's ledger's.
    pub fn held(&self) -> HeldMemory {
        let mut held = HeldMemory::default();
        for (id, instance) in &self.instances {
            if !matches!(
                instance.state,
                ServiceState::Starting | ServiceState::Ready | ServiceState::Stopping
            ) {
                continue;
            }
            let Some(claim) = &instance.record.spec.claim else {
                held.unclaimed.push(*id);
                continue;
            };
            for part in &claim.0 {
                let place = held
                    .devices
                    .iter()
                    .position(|device| device.device == part.device)
                    .unwrap_or_else(|| {
                        held.devices.push(DeviceHeld {
                            device: part.device.clone(),
                            held_bytes: 0,
                            claims: Vec::new(),
                        });
                        held.devices.len() - 1
                    });
                let device = &mut held.devices[place];
                device.held_bytes = device.held_bytes.saturating_add(part.bytes);
                match device.claims.iter_mut().find(|held| held.service_id == *id) {
                    Some(own) => own.bytes = own.bytes.saturating_add(part.bytes),
                    None => device.claims.push(HeldClaim {
                        service_id: *id,
                        bytes: part.bytes,
                    }),
                }
            }
        }
        held
    }

    /// Stops every instance. Called when the supervisor is dropped; whoever holds one calls
    /// it on an interrupt, a termination signal and a closing console too (D-F10-21).
    pub fn shutdown(&mut self) {
        let ids: Vec<ServiceId> = self.instances.keys().copied().collect();
        for id in ids {
            if self.is_external(id) {
                // Left running as it was found: it is not Fire's (D-F10-130).
                self.forget_running(id);
            } else {
                let _ = self.stop(id);
            }
        }
    }

    /// Whether every socket listening on `port` is owned by an account the external instance
    /// records — at `user` scope, by the person Fire runs as (D-F10-130). `Err`: nothing listens
    /// (`EXTERNAL_NOT_RUNNING`), or another account does, or the owner cannot be read
    /// (`EXTERNAL_NOT_ITS_OWNER`): an owner that cannot be read is no owner.
    fn its_owner_listens(&self, spec: &ServiceSpec, port: u16) -> Result<(), StartError> {
        let Some(external) = &spec.external else {
            return Ok(());
        };
        let listening = self
            .socket_owners
            .listening(port)
            .map_err(|_| StartError::ExternalNotItsOwner)?;
        if listening.is_empty() {
            return Err(StartError::ExternalNotRunning);
        }
        let own = match external.scope {
            ServiceScope::User => {
                Some(crate::sockets::own_account().map_err(|_| StartError::ExternalNotItsOwner)?)
            }
            ServiceScope::System => None,
        };
        let allowed = |owner: &String| {
            external.owners.contains(owner) && own.as_ref().is_none_or(|own| own == owner)
        };
        if listening.iter().all(allowed) {
            Ok(())
        } else {
            Err(StartError::ExternalNotItsOwner)
        }
    }

    /// What the log says of a listener that is not the install's: the port and the accounts.
    fn not_its_owner(&self, spec: &ServiceSpec, port: u16) -> String {
        let listening = self.socket_owners.listening(port).map_or_else(
            |why| format!("an owner that could not be read ({why})"),
            |owners| owners.join(", "),
        );
        let owners = spec
            .external
            .as_ref()
            .map(|external| external.owners.join(", "))
            .unwrap_or_default();
        format!(
            "port {port} is listened on by {listening}, and the install is run by {owners}:              nothing is sent to it"
        )
    }

    /// Whether the instance is of an install Fire did not make (D-F10-130).
    fn is_external(&self, id: ServiceId) -> bool {
        self.instances
            .get(&id)
            .is_some_and(|instance| instance.record.spec.external.is_some())
    }

    /// Forgets that an external instance answers, touching nothing of it.
    fn forget_running(&mut self, id: ServiceId) {
        if let Some(instance) = self.instances.get_mut(&id) {
            instance.running = None;
            instance.restart_due = None;
        }
    }

    // ── watching ─────────────────────────────────────────────────────────────

    /// Looks at every instance once: one whose process has ended becomes `exited`, with how
    /// it ended; while serving, one whose definition says `on-failure` is started again when
    /// its pause is over, and becomes `degraded` when it has ended as often as its limit
    /// (D-F10-19). Inside a run nothing is started again.
    pub fn tend(&mut self) {
        let ids: Vec<ServiceId> = self.instances.keys().copied().collect();
        for id in ids {
            self.tend_one(id);
        }
    }

    fn tend_one(&mut self, id: ServiceId) {
        let Some(instance) = self.instances.get_mut(&id) else {
            return;
        };
        let ended = match instance
            .running
            .as_mut()
            .map(|running| &mut running.process)
        {
            Some(Process::Child(child)) => child.poll().ok().flatten(),
            // An install Fire did not make is never seen to end, and never started again.
            Some(Process::External) | None => None,
            Some(Process::Container { runtime, name }) => {
                self.containers
                    .as_deref()
                    .and_then(|calls| match calls.inspect(*runtime, name) {
                        Ok(Some(found)) if found.running => None,
                        Ok(_) => Some(container_ended()),
                        // Not known is not ended.
                        Err(_) => None,
                    })
            }
        };
        if let Some(mut exit) = ended {
            let container = instance
                .running
                .as_ref()
                .and_then(|running| match &running.process {
                    Process::Container { runtime, name } => Some((*runtime, name.clone())),
                    Process::Child(_) | Process::External => None,
                });
            instance.running = None;
            let release = instance.record.kb_release;
            let stopping = instance.state == ServiceState::Stopping;
            // An ended container is removed, so that its name is free for the next start.
            if let Some((runtime, name)) = container {
                if let Some(calls) = self.containers.as_deref() {
                    let _ = calls.remove(runtime, &name);
                }
                record::clear_container(self.dir, self.lock, id);
            }
            if stopping {
                // This was an explicit stop. It must not count towards the crash limit
                // or schedule an automatic restart, even if the runtime answered late.
                exit.by = EndedBy::Fire;
                let _ = self.stopped(id, exit);
                return;
            }
            record::clear_running(self.dir, self.lock, id);
            let log = record::engine_log(id);
            let fixes = self.release.fixes(
                release,
                exit.code,
                &log::end_of(&self.dir.path(&log), self.limits.signal_scan_bytes),
            );
            let by = exit.by;
            if let Some(instance) = self.instances.get_mut(&id) {
                instance.last_exit = Some(exit.into_report(ExitPhase::Ready, &log, fixes));
            }
            let _ = self.shift(id, ServiceState::Exited, MoveReason::Ended);
            self.note(id, "the process ended by itself");
            if by == EndedBy::Itself {
                self.ended_by_itself(id);
            }
        }
        let due = self.instances.get(&id).is_some_and(|instance| {
            instance
                .restart_due
                .is_some_and(|due| Instant::now() >= due)
        });
        if due {
            if let Some(instance) = self.instances.get_mut(&id) {
                instance.restart_due = None;
                instance.restarts.push_back(Instant::now());
                instance.next_start = Some(MoveReason::Restart);
            }
            self.note(id, "started again after ending by itself");
            // A start that fails is one more end, and counts against the same limit.
            if self.start_once(id, &AtomicBool::new(false)).is_err() {
                self.ended_by_itself(id);
            }
        }
    }

    /// Counts an end and says what follows: a restart after a pause, or `degraded`.
    fn ended_by_itself(&mut self, id: ServiceId) {
        let serving = self.purpose == Purpose::Serve;
        let (pause, pause_max) = (self.limits.restart_pause, self.limits.restart_pause_max);
        let Some(instance) = self.instances.get_mut(&id) else {
            return;
        };
        let now = Instant::now();
        let inside = |at: &Instant| now.duration_since(*at) <= RESTART_WINDOW;
        instance.ends.push_back(now);
        instance.ends.retain(inside);
        instance.restarts.retain(inside);
        let policy = instance.record.spec.restart;
        // A limit that is not stated is not "unlimited": then nothing is started again.
        let (RestartMode::OnFailure, Some(limit), true) =
            (policy.policy, policy.max_in_10_min, serving)
        else {
            return;
        };
        let ends = u32::try_from(instance.ends.len()).unwrap_or(u32::MAX);
        if ends < limit {
            // The pause doubles with every end, up to its bound.
            let doubled = pause.saturating_mul(1_u32 << (ends - 1).min(16));
            instance.restart_due = Some(now + doubled.min(pause_max));
        } else {
            let _ = self.shift(id, ServiceState::Degraded, MoveReason::RestartLimit);
            self.note(id, "degraded: it ended as often as its limit allows");
        }
    }

    // ── what is known of an instance ─────────────────────────────────────────

    /// An instance now. `None`: no instance has the id.
    pub fn status(&mut self, id: ServiceId) -> Option<ServiceStatus> {
        self.tend_one(id);
        let instance = self.instances.get(&id)?;
        let spec = &instance.record.spec;
        Some(ServiceStatus {
            service_id: id,
            definition: spec.definition.clone(),
            engine: spec.engine.clone(),
            slot: spec.slot.clone(),
            model: spec.model.clone(),
            state: instance.state,
            since: instance.since,
            pid: instance
                .running
                .as_ref()
                .and_then(|running| match &running.process {
                    Process::Child(child) => Some(child.id()),
                    Process::Container { .. } | Process::External => None,
                }),
            port: instance.running.as_ref().map(|running| running.port),
            restarts: u32::try_from(instance.restarts.len()).unwrap_or(u32::MAX),
            upstream_auth: spec.api.auth,
            last_exit: instance.last_exit.clone(),
            load: instance.load.clone(),
            log: record::engine_log(id).as_str().to_owned(),
            // Fire confined nothing of what it did not start: that has none.
            confinement: instance
                .running
                .as_ref()
                .and_then(|running| running.confinement.clone()),
            account: instance
                .running
                .as_ref()
                .and_then(|running| running.account.clone()),
            // What may be asked of it is the server's to say (spec F12, `AR-F12-F14-12`).
            offers: Vec::new(),
            external: spec.external.clone(),
        })
    }

    /// Every instance now, sorted by id.
    pub fn list(&mut self) -> Vec<ServiceStatus> {
        let ids: Vec<ServiceId> = self.instances.keys().copied().collect();
        ids.into_iter().filter_map(|id| self.status(id)).collect()
    }

    /// Whether an instance that ended by itself is waiting to be started again. `false` for an
    /// id nobody has, and for an instance that runs, was stopped, or is `degraded`: only an
    /// end that a restart follows says `true`, so that whoever answers for the instance can
    /// tell "it will be back" from "it will not be, by itself" (spec F11, D-F11-20).
    pub fn restart_pending(&self, id: ServiceId) -> bool {
        self.instances
            .get(&id)
            .is_some_and(|instance| instance.restart_due.is_some())
    }

    /// The instance as its record holds it: the document `service.json` holds — as it was
    /// registered, or as a tuning replaced it (D-F10-61).
    pub fn record(&self, id: ServiceId) -> Option<&ServiceRecord> {
        self.instances.get(&id).map(|instance| &instance.record)
    }

    /// Where the router reaches an instance. `None`: it is not `ready`, or — for an instance
    /// of an install Fire did not make — what listens on its port is not the install's owner's,
    /// or cannot be told, now (D-F10-130).
    pub fn upstream(&self, id: ServiceId) -> Option<Upstream> {
        let instance = self.instances.get(&id)?;
        let running = instance.running.as_ref()?;
        if matches!(running.process, Process::External)
            && self
                .its_owner_listens(&instance.record.spec, running.port)
                .is_err()
        {
            return None;
        }
        (instance.state == ServiceState::Ready).then(|| Upstream {
            port: running.port,
            secret: running.secret.clone(),
        })
    }

    /// What an instance's process holds now. `None`: it has no process.
    pub fn sample(&self, id: ServiceId) -> Option<ProcessSample> {
        Some(match &self.instances.get(&id)?.running.as_ref()?.process {
            Process::Child(child) => child.sample(),
            Process::Container { .. } => container_sample(),
            Process::External => external_sample(),
        })
    }

    /// Marks the beginning of a window over which the machine's load is to be stated,
    /// naming the instance whose own share is to be taken out of it, if any (D-F10-24).
    pub fn load_begin(&self, of: Option<ServiceId>) -> LoadMark {
        sample::begin(
            of.and_then(|id| self.sample(id))
                .and_then(|sample| sample.cpu_ms),
        )
    }

    /// Ends the window `mark` began, naming the same instance.
    pub fn load_end(&self, mark: &LoadMark, of: Option<ServiceId>) -> LoadSample {
        sample::end(
            mark,
            of.and_then(|id| self.sample(id))
                .and_then(|sample| sample.cpu_ms),
            (self.memory)(),
            self.limits.load_window_min,
        )
    }
}

impl Drop for Supervisor<'_> {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Why a wait for readiness ended without readiness.
enum Wait {
    /// The process ended.
    Exited(Exit),
    /// Fire gives the start up: its time ran out, or it was cancelled.
    Gave(StartError),
    /// Something else went wrong.
    Other(SupervisorError),
}

/// Sleeps what is left of a window, looking at the cancel flag.
fn wait_out(mark: &LoadMark, window: Duration, cancel: &AtomicBool) -> Result<(), SupervisorError> {
    let began = Instant::now();
    let left = window.saturating_sub(sample::elapsed(mark));
    while began.elapsed() < left {
        if cancel.load(Ordering::Relaxed) {
            return Err(failed(StartError::Cancelled));
        }
        std::thread::sleep(
            left.saturating_sub(began.elapsed())
                .min(Duration::from_millis(20)),
        );
    }
    Ok(())
}

/// How a container that ended by itself is seen: its runtime keeps its exit code, which Fire
/// does not ask, so the code is absent (D-F10-103, D-F10-105).
fn container_ended() -> Exit {
    Exit {
        at: Timestamp::now(),
        code: None,
        signal: None,
        by: EndedBy::Itself,
    }
}

/// What a container holds, as Fire reads it: nothing, and the scope says why (D-F10-81).
/// A sample of the server of an install Fire did not make: its process is not Fire's, and
/// nothing is read of it (D-F10-130).
fn external_sample() -> ProcessSample {
    ProcessSample {
        scope: SampleScope::External,
        ..container_sample()
    }
}

fn container_sample() -> ProcessSample {
    ProcessSample {
        at: Timestamp::now(),
        scope: SampleScope::Container,
        resident_bytes: None,
        resident_peak_bytes: None,
        private_bytes: None,
        cpu_ms: None,
        source: fire_types::measure::ProcessSources::default(),
    }
}

/// What a container is started with, as its processes see it.
struct Inside {
    args: Vec<String>,
    env: BTreeMap<String, String>,
    /// The start's secret, by the variable it is handed in (D-F10-132).
    secrets: BTreeMap<String, SecretValue>,
    mounts: Vec<Mount>,
}

/// The arguments, the environment and the mounts of a container instance's start (D-F10-104):
/// each path under the state root a value names is mounted read-only at
/// `<CONTAINER_ROOT>/<path>` and handed as that path; the instance's folder is mounted
/// read-write at `<CONTAINER_ROOT>/<CONTAINER_INSTANCE>`, with the secret's file in it; the port
/// is the one its server listens on inside. The secret itself is apart from both, by the name of
/// the variable that takes it (D-F10-132).
fn render_inside(
    dir: &StateDir,
    id: ServiceId,
    exec: &RecordedExec,
    inside_port: u16,
    secret: Option<&SecretValue>,
) -> Result<Inside, SupervisorError> {
    let folder = record::folder(id);
    let instance = format!("{CONTAINER_ROOT}/{CONTAINER_INSTANCE}");
    let mut mounts = vec![Mount {
        source: dir.path(&folder).to_string_lossy().into_owned(),
        target: instance.clone(),
        read_only: false,
    }];
    let key_file = record::key_file(id, exec.key_file.as_ref());
    let key_name = key_file
        .as_str()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_owned();
    let mut one = |value: &ResolvedValue| -> Result<String, SupervisorError> {
        // A value after a literal is the literal and then the value, as one text (D-F04-172).
        let (prefix, whole) = value.split();
        let text = match whole {
            Whole::Text(text) => text.to_owned(),
            Whole::Late(ServiceRef::Port) => inside_port.to_string(),
            Whole::Late(ServiceRef::UpstreamKeyFile) => format!("{instance}/{key_name}"),
            Whole::Late(ServiceRef::UpstreamKey) => {
                return Err(SupervisorError::NotRegistrable(
                    "a container's secret is one whole environment value or a file, never a part \
                     of its runtime's command",
                ));
            }
            // The same folder as a program is handed, inside the instance's own, which is
            // mounted read-write (D-F10-122).
            Whole::Late(ServiceRef::StateDir) => format!("{instance}/{}", record::STATE),
            Whole::Path(path) => {
                let under = RelPath::new(path).map_err(|_| {
                    SupervisorError::NotRegistrable("a path is not a path under the state root")
                })?;
                let target = format!("{CONTAINER_ROOT}/{path}");
                if !mounts.iter().any(|mount| mount.target == target) {
                    mounts.push(Mount {
                        source: dir.path(&under).to_string_lossy().into_owned(),
                        target: target.clone(),
                        read_only: true,
                    });
                }
                target
            }
            Whole::Stored(_) | Whole::StoredFolder(_) => {
                return Err(SupervisorError::NotRegistrable(
                    "an artifact was not turned into a path before the start",
                ));
            }
        };
        Ok(format!("{prefix}{text}"))
    };
    let args = exec.args.iter().map(&mut one).collect::<Result<_, _>>()?;
    let mut env = BTreeMap::new();
    let mut secrets = BTreeMap::new();
    for (name, value) in &exec.env {
        if is_secret(value) {
            let secret = secret.ok_or(SupervisorError::NotRegistrable("no secret was made"))?;
            secrets.insert(name.clone(), secret.clone());
        } else {
            env.insert(name.clone(), one(value)?);
        }
    }
    Ok(Inside {
        args,
        env,
        secrets,
        mounts,
    })
}

/// Whether a value is the start's secret and nothing beside it.
fn is_secret(value: &ResolvedValue) -> bool {
    matches!(
        value,
        ResolvedValue::Late {
            late: ServiceRef::UpstreamKey
        }
    )
}

/// Whether each variable that takes the start's secret has a plain name. A container's runtime is
/// told the variable by its name alone, and one of them reads a name that ends in `*` as every
/// variable of its own that begins so (D-F10-132).
fn secrets_are_named_plainly(exec: &RecordedExec) -> bool {
    exec.env
        .iter()
        .filter(|(_, value)| is_secret(value))
        .all(|(name, _)| env::is_plain(name))
}

/// What the plan claims in system memory: the parts of the claim that are system memory, or
/// memory the processor shares. `None`: there is no claim, or none of it is system memory.
fn claimed_system_bytes(spec: &ServiceSpec) -> Option<u64> {
    system_parts(spec)
        .map(|part| part.bytes)
        .reduce(u64::saturating_add)
}

/// The parts of the claim that are system memory, or memory the processor shares.
fn system_parts(spec: &ServiceSpec) -> impl Iterator<Item = &ClaimedMemory> {
    spec.claim
        .iter()
        .flat_map(|claim| &claim.0)
        .filter(|part| matches!(part.pool, MemoryPool::Ram | MemoryPool::Unified))
}

/// The claim's parts on cards, summed per card, in the order the claim first names each:
/// what step 3 checks against each card's free memory and a release waits on.
fn card_parts(spec: &ServiceSpec) -> Vec<(String, u64)> {
    let mut parts: Vec<(String, u64)> = Vec::new();
    for part in spec.claim.iter().flat_map(|claim| &claim.0) {
        if part.pool != MemoryPool::Vram {
            continue;
        }
        match parts.iter_mut().find(|(device, _)| *device == part.device) {
            Some((_, bytes)) => *bytes = bytes.saturating_add(part.bytes),
            None => parts.push((part.device.clone(), part.bytes)),
        }
    }
    parts
}

fn values(exec: &RecordedExec) -> impl Iterator<Item = &ResolvedValue> {
    exec.args.iter().chain(exec.env.values())
}

/// The paths under the state root the instance's values name, whole or after a literal, each
/// once and in the values' order: what a start hands the engine to read (spec F19, D-F19-79).
fn reads(exec: &RecordedExec) -> Vec<RelPath> {
    let mut reads: Vec<RelPath> = Vec::new();
    for value in values(exec) {
        if let Whole::Path(path) = value.split().1
            && let Ok(path) = RelPath::new(path)
            && !reads.contains(&path)
        {
            reads.push(path);
        }
    }
    reads
}

fn uses(exec: &RecordedExec, reference: ServiceRef) -> bool {
    values(exec).any(|value| value.split().1 == Whole::Late(reference))
}

/// The variable a container's process finds its home in (spec F19, D-F19-70).
const HOME: &str = "HOME";

/// The home folder inside an instance's folder on Linux, where containers run: the one
/// `HOME` points into for a process engine (D-F10-10).
fn home_folder() -> &'static str {
    env::System::Linux
        .folders()
        .iter()
        .find(|(name, _)| *name == HOME)
        .map_or("home", |(_, inside)| inside)
}

/// Whether a start makes a secret: the definition hands one to the engine, or says requests
/// present one.
fn needs_secret(spec: &ServiceSpec) -> bool {
    spec.api.auth != UpstreamAuth::None
        || uses(&spec.exec, ServiceRef::UpstreamKey)
        || uses(&spec.exec, ServiceRef::UpstreamKeyFile)
}

fn bearer_of<'s>(spec: &ServiceSpec, secret: Option<&'s SecretValue>) -> Option<&'s str> {
    match spec.api.auth {
        UpstreamAuth::Bearer => secret.map(SecretValue::expose),
        UpstreamAuth::None => None,
    }
}

/// 256 random bits from the system, written as hexadecimal (D-F10-13).
fn new_secret() -> Result<SecretValue, SupervisorError> {
    use std::fmt::Write as _;

    let mut bits = [0_u8; 32];
    getrandom::fill(&mut bits)
        .map_err(|_| SupervisorError::NotRegistrable("the system gave no random bits"))?;
    let mut text = String::with_capacity(64);
    for byte in bits {
        let _ = write!(text, "{byte:02x}");
    }
    Ok(SecretValue::new(&text))
}

/// Whether `spec` is of the same instance as `held`: its definition, engine, slot, model and
/// file. A tuning varies how an instance is started, never what it is (D-F10-61).
fn same_instance(held: &ServiceSpec, spec: &ServiceSpec) -> Result<(), SupervisorError> {
    let same = held.definition == spec.definition
        && held.engine == spec.engine
        && held.slot == spec.slot
        && held.model == spec.model
        && held.artifact == spec.artifact;
    if same {
        Ok(())
    } else {
        Err(SupervisorError::NotRegistrable(
            "a configuration of an instance is of its own definition, engine, slot, model and \
             file",
        ))
    }
}

/// The names of `exec`'s environment that tell an interpreter the program carries where its own
/// library is (spec F10, D-F10-121): `PYTHONHOME` and `PYTHONPATH`, each set to exactly one
/// path — a whole `path` value, never text and never after a prefix — that is a folder strictly
/// inside the folder the program was unpacked into, the folder of its own manifest. Either
/// set any other way is `ENV_RESERVED`, as before; a container instance sets neither.
fn interpreter_homes(
    dir: &StateDir,
    exec: &RecordedExec,
) -> Result<std::collections::BTreeSet<String>, SupervisorError> {
    let mut homes = std::collections::BTreeSet::new();
    for (name, value) in &exec.env {
        if !env::is_interpreter_home(name) {
            continue;
        }
        let reserved = || failed(StartError::EnvReserved);
        if exec.container.is_some() {
            return Err(reserved());
        }
        let ("", Whole::Path(path)) = value.split() else {
            return Err(reserved());
        };
        let Some((unpacked, _, _)) = crate::program::manifest_above(dir, &exec.bin) else {
            return Err(reserved());
        };
        let inside = path
            .strip_prefix(unpacked.as_str())
            .is_some_and(|rest| rest.len() > 1 && rest.starts_with('/'));
        // The folder itself, and every folder between it and the unpack, never a link to one:
        // each is read without following a link, as the program is.
        let folder = inside && {
            let mut walked = unpacked.as_str().to_owned();
            path[unpacked.as_str().len() + 1..].split('/').all(|part| {
                walked = format!("{walked}/{part}");
                RelPath::new(&walked)
                    .ok()
                    .and_then(|step| std::fs::symlink_metadata(dir.path(&step)).ok())
                    .is_some_and(|found| found.is_dir())
            })
        };
        if !folder {
            return Err(reserved());
        }
        homes.insert(name.clone());
    }
    Ok(homes)
}

/// What Fire did not install has nothing of Fire's to start: no program, no container, no
/// argument, no value (D-F10-130). It is asked whether it answers, and nothing else.
fn check_external(spec: &ServiceSpec) -> Result<(), SupervisorError> {
    let exec = &spec.exec;
    if !exec.bin.is_empty()
        || exec.container.is_some()
        || !exec.args.is_empty()
        || !exec.env.is_empty()
    {
        return Err(SupervisorError::NotRegistrable(
            "an instance of an install Fire did not make has nothing for Fire to start",
        ));
    }
    if spec.ready.is_empty() {
        return Err(SupervisorError::NotRegistrable(
            "an instance has no `ready` probe",
        ));
    }
    Ok(())
}

/// What a definition may ask for the start's secret: whole, never where every user of the machine
/// can read it, and its file in a form the engine is told the place of (D-F10-142).
fn check_secret(exec: &RecordedExec) -> Result<(), SupervisorError> {
    let secret_argument = exec
        .args
        .iter()
        .any(|value| value.split().1 == Whole::Late(ServiceRef::UpstreamKey));
    if secret_argument {
        return Err(SupervisorError::NotRegistrable(
            "the secret is an argument, which every user of the machine can read",
        ));
    }
    if exec.key_file.is_some() && !uses(exec, ServiceRef::UpstreamKeyFile) {
        return Err(SupervisorError::NotRegistrable(
            "the form of the secret's file is stated, and nothing tells the engine where that \
             file is",
        ));
    }
    // After a literal the secret would be a part of a longer text, which no redactor knows
    // (spec F04, D-F04-172): it is only ever one whole environment value.
    let secret_joined = values(exec).any(|value| {
        matches!(
            value,
            ResolvedValue::Prefixed {
                then: JoinedValue::Late {
                    late: ServiceRef::UpstreamKey
                },
                ..
            }
        )
    });
    if secret_joined {
        return Err(SupervisorError::NotRegistrable(
            "the secret is the end of a prefixed value, and it is only ever one whole \
             environment value",
        ));
    }
    Ok(())
}

/// What a spec must be before an instance of it exists.
fn check_spec(spec: &ServiceSpec, dir: &StateDir) -> Result<(), SupervisorError> {
    if spec.external.is_some() {
        return check_external(spec);
    }
    // `PYTHONHOME` and `PYTHONPATH` set to a folder of the program's own unpack are its own
    // interpreter's, and checked as such; every other reserved name stays refused (D-F10-121).
    let homes = interpreter_homes(dir, &spec.exec)?;
    let names: BTreeMap<String, String> = spec
        .exec
        .env
        .keys()
        .filter(|name| !homes.contains(*name))
        .map(|name| (name.clone(), String::new()))
        .collect();
    env::check(&names).map_err(|_| failed(StartError::EnvReserved))?;
    // A device's selector is handed in a name of its own: never a reserved one, and never one
    // the definition states too (D-F10-63).
    if let Some(choice) = &spec.device
        && (env::is_reserved(&choice.env)
            || names
                .keys()
                .any(|name| name.eq_ignore_ascii_case(&choice.env)))
    {
        return Err(failed(StartError::EnvReserved));
    }
    // A container's server listens on its own port inside; the port Fire chose is published
    // to it (D-F10-102). A program must be told the port.
    if spec.exec.container.is_none() && !uses(&spec.exec, ServiceRef::Port) {
        return Err(failed(StartError::PortNotTaken));
    }
    if spec.exec.container.is_some() != spec.exec.bin.is_empty() {
        return Err(SupervisorError::NotRegistrable(
            "an instance runs exactly one of a program and a container",
        ));
    }
    if spec.exec.container.is_some() && !secrets_are_named_plainly(&spec.exec) {
        return Err(SupervisorError::NotRegistrable(
            "the variable a container's secret is handed in is named by other characters than \
             letters, digits and underscores",
        ));
    }
    if values(&spec.exec)
        .any(|value| matches!(value.split().1, Whole::Stored(_) | Whole::StoredFolder(_)))
    {
        return Err(SupervisorError::NotRegistrable(
            "an artifact was not turned into a path before the instance was registered",
        ));
    }
    check_secret(&spec.exec)?;
    for value in values(&spec.exec) {
        if let Whole::Path(path) = value.split().1
            && RelPath::new(path).is_err()
        {
            return Err(SupervisorError::NotRegistrable(
                "a path is not a path under the state root",
            ));
        }
    }
    if spec.exec.container.is_none() && RelPath::new(&spec.exec.bin).is_err() {
        return Err(SupervisorError::NotRegistrable(
            "the program is not a path under the state root",
        ));
    }
    if spec.ready.is_empty() {
        return Err(SupervisorError::NotRegistrable(
            "there is no `ready` probe, so nothing says when the engine can be used",
        ));
    }
    if spec
        .ready
        .iter()
        .chain(&spec.proof)
        .any(|probe| !probe::is_resolved(&probe.expect))
    {
        return Err(SupervisorError::NotRegistrable(
            "a probe's expectation still names a parameter of the recipe",
        ));
    }
    Ok(())
}

/// The arguments and the environment of one start: text as it is, the port and the secret
/// filled in at this moment and at no other, and a path under the state root as this
/// machine's absolute path, exactly as the program's own is (`AR-F10-1`). An artifact that
/// was never turned into a path is refused.
fn render(
    dir: &StateDir,
    exec: &RecordedExec,
    port: u16,
    secret: Option<&SecretValue>,
    (key_file, state): (&RelPath, &RelPath),
) -> Result<(Vec<String>, BTreeMap<String, String>), SupervisorError> {
    let one = |value: &ResolvedValue| -> Result<String, SupervisorError> {
        // A value after a literal is the literal and then the value, as one text (D-F04-172).
        let (prefix, whole) = value.split();
        let text = match whole {
            Whole::Text(text) => text.to_owned(),
            Whole::Late(ServiceRef::Port) => port.to_string(),
            Whole::Late(ServiceRef::UpstreamKey) => secret
                .map(|secret| secret.expose().to_owned())
                .ok_or(SupervisorError::NotRegistrable("no secret was made"))?,
            Whole::Late(ServiceRef::UpstreamKeyFile) => {
                dir.path(key_file).to_string_lossy().into_owned()
            }
            // The folder of the instance's own that its program may write (D-F10-122).
            Whole::Late(ServiceRef::StateDir) => dir.path(state).to_string_lossy().into_owned(),
            Whole::Path(path) => {
                let under = RelPath::new(path).map_err(|_| {
                    SupervisorError::NotRegistrable("a path is not a path under the state root")
                })?;
                dir.path(&under).to_string_lossy().into_owned()
            }
            Whole::Stored(_) | Whole::StoredFolder(_) => {
                return Err(SupervisorError::NotRegistrable(
                    "an artifact was not turned into a path before the start",
                ));
            }
        };
        Ok(format!("{prefix}{text}"))
    };
    let args = exec.args.iter().map(one).collect::<Result<_, _>>()?;
    let env = exec
        .env
        .iter()
        .map(|(name, value)| Ok((name.clone(), one(value)?)))
        .collect::<Result<_, SupervisorError>>()?;
    Ok((args, env))
}
