// SPDX-License-Identifier: Apache-2.0
//! The one launcher (spec F10, D-F10-5, D-F10-10, D-F10-11, D-F10-20; spec F04, D-F04-33).
//!
//! Every program Fire starts that came from an artifact is started here: an engine's server,
//! a recipe's `run` step, and the local brain's sidecar once it has moved. This is the only
//! module of the workspace's shipped sources, beside a closed list, that names the standard
//! library's process type — and on Windows it does not use it at all: the process is created
//! by the system-call module, inside its containment (see `os::windows`).

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use fire_state::{RelPath, StateDir, StateError, StateLock};
use fire_types::Timestamp;
use fire_types::confine::Confinement;
use fire_types::ids::KbRef;
use fire_types::measure::ProcessSample;
use fire_types::service::{EndedBy, ExitPhase, ExitReport, ProcessStart, StartError, StopSignal};

use crate::account::RunAs;
use crate::confine::{Confine, FolderLack, Lacking};
use crate::env::{self, EnvError, System};
use crate::limits::Limits;
use crate::log::{self, Captured, Sink};
use crate::program::VerifiedProgram;

/// How a program is to be started. The program itself is not part of it: that is a
/// [`VerifiedProgram`], which only a check can make.
#[derive(Debug, Clone)]
pub struct LaunchSpec {
    /// The arguments, element for element as the program is to receive them. The program's
    /// own name is not among them. Nothing is split, joined or interpreted.
    pub args: Vec<String>,
    /// What the caller adds to the environment built from nothing ([`crate::env`]). A
    /// reserved name is refused before anything is created.
    pub env: BTreeMap<String, String>,
    /// `PYTHONHOME` and `PYTHONPATH`, each a folder of the program's own unpack, as the
    /// supervisor checked them (spec F10, D-F10-121). Empty for everything else.
    pub interpreter: BTreeMap<String, String>,
    /// The program's working folder, relative to the state root: an instance's folder, or a
    /// step's scratch folder. The home, cache and temporary folders of the environment are
    /// made inside it.
    pub folder: RelPath,
    /// The file both of the program's outputs are captured to, relative to the state root.
    /// It is added to, not replaced.
    pub log: RelPath,
    /// How much of the output is kept, and how.
    pub capture: Capture,
    /// What the process is to be confined by (spec F10, §10.3). What was applied is
    /// [`Child::confinement`], which may be less, and says why.
    pub confine: Confine,
    /// The account the program runs as (spec F10, D-F10-111, D-F10-112; spec F19, D-F19-62,
    /// D-F19-68). `None`: as Fire's own account.
    pub run_as: Option<RunAs>,
}

/// How a program's output is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    /// One file of at most `keep_bytes`: the first half and the last half, with a line saying
    /// how much was dropped between them. A `run` step's output (spec F04, D-F04-39).
    Bounded {
        /// The most output that is kept, in bytes.
        keep_bytes: u64,
    },
    /// Everything, as it arrives, in files that rotate at `rotate_bytes`, of which `files` are
    /// kept in all. An engine's log (spec F10, D-F10-22).
    Rotating {
        /// The size at which the file rotates, in bytes.
        rotate_bytes: u64,
        /// How many files are kept, the one being written included.
        files: u32,
    },
}

/// Why a program was not started, or could not be ended.
#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    /// The caller's environment states a reserved or unusable name (`ENV_RESERVED`).
    #[error(transparent)]
    Environment(#[from] EnvError),
    /// An argument holds a NUL, which no system can pass to a program.
    #[error("argument {index} holds a NUL and cannot be passed to a program")]
    Argument {
        /// The argument's place in the array, from nought.
        index: usize,
    },
    /// A folder or the log under the state root could not be made.
    #[error(transparent)]
    State(#[from] StateError),
    /// The log file could not be opened.
    #[error("the output's file could not be opened")]
    Log(#[source] io::Error),
    /// The system would not create the process (`SPAWN_REFUSED`). The system's own error is
    /// carried as it was given, and nothing is worked around.
    #[error("the system would not create the process")]
    Refused(#[source] io::Error),
    /// The folder the program was to work in cannot hold the confinement asked of it
    /// (`CONFINEMENT_UNAVAILABLE`, spec F10, D-F10-87): the program was not started, and is
    /// never started without it.
    #[error(
        "the program was not started: its folder {} cannot confine it, because {}; to fix it, {}",
        folder.as_str(),
        lack.fact(),
        lack.fix()
    )]
    Unconfinable {
        /// The folder, relative to the state root.
        folder: RelPath,
        /// What it lacks.
        lack: FolderLack,
        /// The system's own error code, where it gave one.
        system: Option<i32>,
    },
    /// The system refused a question about the process, or the order to end it.
    #[error("the system refused to end or to report on the process")]
    System(#[source] io::Error),
    /// The process was ended for certain and the system did not report it gone in time.
    #[error("the process was ended and the system has not reported it gone")]
    NotGone,
}

impl LaunchError {
    /// The code of a start this error is, where the closed list has one.
    pub const fn start_error(&self) -> Option<StartError> {
        match self {
            Self::Environment(EnvError::Reserved { .. }) => Some(StartError::EnvReserved),
            Self::Refused(_) => Some(StartError::SpawnRefused),
            _ => None,
        }
    }

    /// The system's own error code of a refused creation. `None`: this is not a refusal, or
    /// the system gave no code.
    pub fn system_code(&self) -> Option<i32> {
        match self {
            Self::Refused(error) => error.raw_os_error(),
            Self::Unconfinable { system, .. } => *system,
            _ => None,
        }
    }

    /// A creation the system refused, as what it is: a folder that cannot confine the program
    /// (D-F10-87), or the system's own refusal.
    fn refused(error: io::Error, folder: &RelPath) -> Self {
        match error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<Lacking>())
        {
            Some(lacking) => Self::Unconfinable {
                folder: folder.clone(),
                lack: lacking.lack,
                system: lacking.system,
            },
            None => Self::Refused(error),
        }
    }
}

/// How a process ended, as far as the launcher can know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exit {
    /// When Fire saw that it had ended.
    pub at: Timestamp,
    /// The exit code as the system reports it; on Windows the unsigned 32-bit value. Absent:
    /// Fire ended it for certain, or a signal did, and no code of the program's exists.
    /// Absent is never `0`.
    pub code: Option<i64>,
    /// The signal that ended it, as the system numbers it. Absent: none did, or the system
    /// has no signals.
    pub signal: Option<i32>,
    /// `Fire`: this handle asked it to end or ended it. `Itself`: it ended without that.
    pub by: EndedBy,
}

impl Exit {
    /// The report of this end, with what only the caller knows: when in the instance's life
    /// it happened, where the output is, and which articles' signals matched.
    pub fn into_report(self, phase: ExitPhase, log: &RelPath, fixes: Vec<KbRef>) -> ExitReport {
        ExitReport {
            at: self.at,
            code: self.code,
            signal: self.signal,
            by: self.by,
            phase,
            fixes,
            log: log.as_str().to_owned(),
        }
    }
}

/// Starts `program`, contained from its first instruction, and returns the handle to it.
///
/// - The arguments are handed to the system as an array; no interpreter is involved.
/// - The environment is built from nothing ([`crate::env`]).
/// - There is no input. Both outputs go, line by line, through the state root's redactor
///   into `spec.log`, kept as `spec.capture` and `limits.log_line_bytes` say.
/// - The process and everything it starts end when the handle is stopped or dropped, and
///   when Fire itself ends — see [`Child`] for what each system can promise.
///
/// The lock is required because folders and a log are made under the state root; a process
/// that does not hold it can start nothing (D-F10-4). The program is used up: the next launch
/// needs a new check (D-F10-10).
///
/// On Linux the child is ended when the **thread** that called this ends: launch from a
/// thread that lives as long as the child is wanted.
pub fn launch(
    dir: &StateDir,
    lock: &StateLock,
    program: VerifiedProgram,
    spec: &LaunchSpec,
    limits: &Limits,
) -> Result<Child, LaunchError> {
    // Everything that can be refused without touching the disk is refused first.
    env::check(&spec.env)?;
    if let Some(index) = spec
        .args
        .iter()
        .position(|argument| argument.contains('\0'))
    {
        return Err(LaunchError::Argument { index });
    }

    let folder = dir.ensure_dir(lock, &spec.folder)?;
    for (_, inside) in System::HOST.folders() {
        dir.ensure_dir(lock, &spec.folder.join(inside)?)?;
    }
    let mut environment = env::build(System::HOST, &folder, &spec.env, |name| {
        std::env::var(name).ok()
    })?;
    // Where an interpreter the program carries finds its library: the supervisor checked each
    // is a folder of the program's own unpack (spec F10, D-F10-121). No other name comes in so.
    for (name, value) in &spec.interpreter {
        if !env::is_interpreter_home(name) || value.contains('\0') {
            return Err(env::EnvError::Reserved { name: name.clone() }.into());
        }
        environment.insert(name.clone(), value.clone());
    }

    let log_path = dir.path(&spec.log);
    if let Some((parent, _)) = spec.log.as_str().rsplit_once('/') {
        dir.ensure_dir(lock, &RelPath::new(parent)?)?;
    }
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(LaunchError::Log)?;

    let (reader, writer) = io::pipe().map_err(LaunchError::Refused)?;
    // On Windows a folder made low is reached from the state root, through handles (spec F19,
    // D-F19-77).
    #[cfg(windows)]
    let at = (dir.root(), folder.as_path());
    #[cfg(unix)]
    let at = folder.as_path();
    let (process, confinement) = Process::create(
        &program,
        &spec.args,
        &environment,
        at,
        writer,
        spec.confine,
        spec.run_as,
    )
    .map_err(|error| LaunchError::refused(error, &spec.folder))?;
    // The check has served its launch; on Windows this also lets go of the program's file.
    drop(program);

    let sink = match spec.capture {
        Capture::Bounded { keep_bytes } => Sink::bounded(file, keep_bytes),
        Capture::Rotating {
            rotate_bytes,
            files,
        } => Sink::rotating(log_path, file, rotate_bytes, files),
    };
    let redactor = dir.redactor().clone();
    let line_bytes = limits.log_line_bytes;
    let (done, output) = mpsc::channel();
    // Not joined: it ends by itself when the last holder of the output's other end is gone,
    // and says so through the channel.
    let reading = std::thread::Builder::new()
        .name("fire-engines-output".to_owned())
        .spawn(move || {
            let _ = done.send(log::copy(reader, sink, &redactor, line_bytes));
        });

    let mut child = Child {
        id: process.id(),
        started: process.started(),
        confinement,
        process,
        log: spec.log.clone(),
        kill_wait: limits.kill_wait,
        asked: false,
        exit: None,
        output: Output::Pending(output),
    };
    if let Err(error) = reading {
        // Nobody reads the output, so the program would block on its first full pipe.
        let _ = child.end();
        return Err(LaunchError::Refused(error));
    }
    Ok(child)
}

/// The output's capture: still being written, finished, or not known.
#[derive(Debug)]
enum Output {
    Pending(Receiver<Captured>),
    Done(Captured),
    /// The reader had not finished when Fire stopped waiting for it.
    Unknown,
}

/// A process this crate started, and the only way to end it.
///
/// **What ends with it.** On Windows the process is in a job object that Fire holds the only
/// handle of: stopping, dropping this value, and the end of Fire's own process — a kill
/// included — end the process and everything it started. On Linux the process leads a group
/// and a session of its own: stopping and dropping signal the whole group; a hard kill of
/// Fire ends the process itself, by the kernel's parent-death signal, and not what it
/// started. On macOS the process leads a group of its own: stopping and dropping signal the
/// group, and a hard kill of Fire ends nothing until the next Fire cleans up (D-F10-21).
///
/// **When the program ends by itself, what it started is ended too**, as soon as this handle
/// sees it: a containment does not outlive its first process.
#[derive(Debug)]
pub struct Child {
    process: Process,
    id: u32,
    started: Option<ProcessStart>,
    confinement: Confinement,
    log: RelPath,
    kill_wait: Duration,
    asked: bool,
    exit: Option<Exit>,
    output: Output,
}

impl Child {
    /// The process id, for a record and for a person. It is never used to find the process:
    /// that is what this handle is for.
    pub fn id(&self) -> u32 {
        self.id
    }

    /// The system's own creation time of the process, exactly as given. `None`: the system
    /// did not say — which is not a time of nought.
    pub fn started(&self) -> Option<ProcessStart> {
        self.started
    }

    /// How the process is confined, as it was applied — never what was asked (spec F10,
    /// D-F10-70). What it could not be is in its notes.
    pub fn confinement(&self) -> &Confinement {
        &self.confinement
    }

    /// The file the output is captured to, relative to the state root.
    pub fn log(&self) -> &RelPath {
        &self.log
    }

    /// What was captured, once the process has ended. `None`: it has not ended, or the
    /// output had not been written out when Fire stopped waiting.
    pub fn captured(&self) -> Option<Captured> {
        match self.output {
            Output::Done(captured) => Some(captured),
            Output::Pending(_) | Output::Unknown => None,
        }
    }

    /// What the process holds now, each figure with the counter it was read from (D-F10-23).
    /// A figure the system does not offer, or refused, is absent. Of the process itself, not
    /// of what it started.
    pub fn sample(&self) -> ProcessSample {
        crate::sample::process_sample(self.process.counters())
    }

    /// Looks at the process without waiting. `Some`: it has ended.
    pub fn poll(&mut self) -> Result<Option<Exit>, LaunchError> {
        self.wait(Duration::ZERO)
    }

    /// Waits at most `timeout` for the process to end by itself. `None`: it is still
    /// running, and nothing was done to it.
    pub fn wait(&mut self, timeout: Duration) -> Result<Option<Exit>, LaunchError> {
        if self.exit.is_none() && self.process.ended(timeout).map_err(LaunchError::System)? {
            self.finish()?;
        }
        Ok(self.exit.clone())
    }

    /// Waits at most `timeout` for the process to end by itself, and ends it if it has not.
    /// The exit says which: `by` is `Fire` when the time ran out.
    pub fn wait_or_end(&mut self, timeout: Duration) -> Result<Exit, LaunchError> {
        match self.wait(timeout)? {
            Some(exit) => Ok(exit),
            None => self.end(),
        }
    }

    /// Asks the process to end, where the system can deliver an asking. Returns whether one
    /// was delivered.
    ///
    /// On Linux and macOS the signal goes to the process's group. On Windows there are no
    /// signals: the console's break event is sent to the process's group when the process
    /// shares Fire's console, and otherwise nothing is. `StopSignal::Kill` is no asking.
    pub fn ask(&mut self, signal: StopSignal) -> bool {
        if self.exit.is_some() {
            return false;
        }
        let delivered = self.process.ask(signal);
        self.asked |= delivered;
        delivered
    }

    /// Stops the process: asks, waits at most `grace` for it to end, then ends everything in
    /// the containment whether or not the asking worked, and waits until the system reports
    /// it gone (D-F10-20). A process that could not be asked is not waited for: a grace is
    /// for a process that knows it was asked.
    pub fn stop(&mut self, signal: StopSignal, grace: Duration) -> Result<Exit, LaunchError> {
        if self.exit.is_none() && self.ask(signal) {
            self.process.ended(grace).map_err(LaunchError::System)?;
        }
        self.end()
    }

    /// Ends everything in the containment, without asking, and waits until the system
    /// reports the process gone. Ending a process that has ended changes nothing.
    pub fn end(&mut self) -> Result<Exit, LaunchError> {
        match &self.exit {
            Some(exit) => Ok(exit.clone()),
            None => self.finish(),
        }
    }

    /// The one place a process's end is made certain and recorded.
    fn finish(&mut self) -> Result<Exit, LaunchError> {
        let ended = self.process.finish(self.kill_wait)?;
        // Every holder of the output's other end is gone now, so the capture ends.
        if let Output::Pending(done) = &self.output {
            self.output = done
                .recv_timeout(self.kill_wait)
                .map_or(Output::Unknown, Output::Done);
        }
        let exit = Exit {
            at: Timestamp::now(),
            // A code exists only when the program ended by itself; the one the system records
            // for a process Fire ended is Fire's, not the program's.
            code: if ended.forced { None } else { ended.code },
            signal: ended.signal,
            by: if ended.forced || self.asked {
                EndedBy::Fire
            } else {
                EndedBy::Itself
            },
        };
        self.exit = Some(exit.clone());
        Ok(exit)
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        if self.exit.is_none() {
            // Nothing can be reported from here. On Windows the job's handle closes right
            // after this, which ends its members even if this failed.
            let _ = self.finish();
        }
    }
}

/// What the system said of an end.
struct Ended {
    /// The exit code, where one exists.
    code: Option<i64>,
    /// The signal that ended the process, where one did.
    signal: Option<i32>,
    /// Whether the process was still running when Fire ended the containment.
    forced: bool,
}

/// How often a wait looks again where the system offers no waiting with a bound.
const LOOK: Duration = Duration::from_millis(10);

// ── Windows: created by the system-call module, inside a job ─────────────────

/// Whether Windows accepted the stop, and the parent's own code if it had already ended.
/// A retry must not mistake Fire's job termination code for the program's own exit code.
#[cfg(any(windows, test))]
#[derive(Debug)]
enum JobStop {
    Running,
    Requested(Option<u32>),
}

#[cfg(any(windows, test))]
impl JobStop {
    fn request(
        &mut self,
        end: impl FnOnce() -> io::Result<Option<u32>>,
    ) -> io::Result<Option<u32>> {
        if let Self::Requested(code) = self {
            return Ok(*code);
        }
        let code = end()?;
        *self = Self::Requested(code);
        Ok(code)
    }
}

/// One deadline covers both the process handle and the other members of its Windows job.
#[cfg(any(windows, test))]
fn wait_for_job(
    timeout: Duration,
    mut wait_for_parent: impl FnMut(Duration) -> io::Result<bool>,
    mut members: impl FnMut() -> io::Result<u32>,
) -> Result<(), LaunchError> {
    let deadline = Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let parent_ended = wait_for_parent(LOOK.min(left)).map_err(LaunchError::System)?;
        if parent_ended && members().map_err(LaunchError::System)? == 0 {
            return Ok(());
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(LaunchError::NotGone);
        }
        // A signalled process handle returns immediately on every subsequent wait.
        // Give the remaining members of its job time to exit without spinning.
        if parent_ended {
            std::thread::sleep(LOOK.min(deadline - now));
        }
    }
}

#[cfg(windows)]
#[derive(Debug)]
struct Process {
    child: crate::os::windows::Process,
    stop: JobStop,
    /// Dropped after `child`, and with it the job's only handle.
    containment: crate::os::windows::Containment,
}

#[cfg(windows)]
impl Process {
    fn create(
        program: &VerifiedProgram,
        arguments: &[String],
        environment: &BTreeMap<String, String>,
        // The state root and, under it, the folder the program works in.
        at: (&std::path::Path, &std::path::Path),
        output: io::PipeWriter,
        confine: Confine,
        // The engines' account, logged on by its name (spec F19, D-F19-68).
        run_as: Option<RunAs>,
    ) -> io::Result<(Self, Confinement)> {
        use std::os::windows::io::AsHandle;

        let containment = crate::os::windows::Containment::new()?;
        let environment: Vec<(String, String)> = environment
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let child = crate::os::windows::create(
            &containment,
            program.path(),
            arguments,
            &environment,
            at,
            output.as_handle(),
            // A step runs at low integrity, in a folder labelled low (D-F10-68), and so does a
            // tool that builds an environment (spec F04, D-F04-164).
            matches!(confine, Confine::Step | Confine::GpuProbe | Confine::Build),
            run_as.map(|run_as| run_as.name),
        )?;
        // Fire keeps no end the program writes to, so the capture ends when the last process
        // of the containment does.
        drop(output);
        Ok((
            Self {
                child,
                stop: JobStop::Running,
                containment,
            },
            crate::confine::windows_outcome(confine),
        ))
    }

    fn id(&self) -> u32 {
        self.child.id()
    }

    fn started(&self) -> Option<ProcessStart> {
        self.child.created().map(|ticks| ProcessStart {
            ticks,
            clock: fire_types::service::StartClock::WindowsFiletime,
        })
    }

    fn counters(&self) -> crate::os::Counters {
        self.child.counters()
    }

    fn ended(&mut self, timeout: Duration) -> io::Result<bool> {
        Ok(self.child.wait(timeout)?.is_some())
    }

    fn ask(&mut self, signal: StopSignal) -> bool {
        match signal {
            StopSignal::Term | StopSignal::Int => self.child.ask(),
            StopSignal::Kill => false,
        }
    }

    fn finish(&mut self, kill_wait: Duration) -> Result<Ended, LaunchError> {
        let own = self
            .stop
            .request(|| {
                let code = self.child.wait(Duration::ZERO)?;
                // End the entire job, even when the parent has already exited.
                self.containment.end()?;
                Ok(code)
            })
            .map_err(LaunchError::System)?;
        wait_for_job(
            kill_wait,
            |wait| Ok(self.child.wait(wait)?.is_some()),
            || self.containment.members(),
        )?;
        // A process that was running a moment ago may have ended by itself in the instant
        // before the job was ended: then the system holds its own code, and not Fire's.
        let last = self
            .child
            .wait(Duration::ZERO)
            .map_err(LaunchError::System)?;
        let code = own.or(last.filter(|code| *code != crate::os::windows::ENDED_BY_FIRE));
        Ok(Ended {
            code: code.map(i64::from),
            signal: None,
            forced: code.is_none(),
        })
    }
}

// ── Linux and macOS: the standard library's process, in a group of its own ───

#[cfg(unix)]
#[derive(Debug)]
struct Process {
    /// Not collected until [`Process::finish`]: until then its id is its own, and the group
    /// it leads can be signalled without reaching anything else.
    child: std::process::Child,
}

#[cfg(unix)]
impl Process {
    fn create(
        program: &VerifiedProgram,
        arguments: &[String],
        environment: &BTreeMap<String, String>,
        folder: &std::path::Path,
        output: io::PipeWriter,
        confine: Confine,
        run_as: Option<RunAs>,
    ) -> io::Result<(Self, Confinement)> {
        use std::process::Stdio;

        let (mut command, confinement, prepared) = confined(program, folder, confine)?;
        command
            .args(arguments)
            .env_clear()
            .envs(environment)
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(output.try_clone()?)
            .stderr(output);
        // The account's device groups and no other, its group and its user, set in the child
        // before anything `contain` and `set` add, so that the request to end with the parent,
        // which the kernel clears when the user changes, is made after (spec F19, D-F19-62,
        // D-F19-74; D-F10-113).
        if let Some(run_as) = run_as {
            crate::os::unix::run_as(&mut command, run_as);
        }
        crate::os::unix::contain(&mut command);
        set(&mut command, &prepared);
        let child = command.spawn()?;
        // `command` is dropped here, and with it Fire's ends of the output: the capture ends
        // when the last process that holds one does. So is what was prepared for the child,
        // which has set it by now.
        Ok((Self { child }, confinement))
    }

    fn id(&self) -> u32 {
        self.child.id()
    }

    fn started(&self) -> Option<ProcessStart> {
        crate::os::unix::created(self.child.id())
    }

    fn counters(&self) -> crate::os::Counters {
        // The child is not collected while this value lives, so its id is still its own.
        crate::os::unix::counters(self.child.id())
    }

    fn ended(&mut self, timeout: Duration) -> io::Result<bool> {
        let deadline = Instant::now() + timeout;
        loop {
            if crate::os::unix::has_ended(self.child.id())? {
                return Ok(true);
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(false);
            }
            std::thread::sleep(LOOK.min(deadline - now));
        }
    }

    fn ask(&mut self, signal: StopSignal) -> bool {
        let signal = match signal {
            StopSignal::Term => crate::os::unix::TERM,
            StopSignal::Int => crate::os::unix::INT,
            StopSignal::Kill => return false,
        };
        crate::os::unix::signal_group(self.child.id(), signal).is_ok()
    }

    fn finish(&mut self, kill_wait: Duration) -> Result<Ended, LaunchError> {
        use std::os::unix::process::ExitStatusExt;

        let id = self.child.id();
        let own = crate::os::unix::has_ended(id).map_err(LaunchError::System)?;
        // The whole group, while its leader is still uncollected and the id is still its own.
        // When the leader has already ended, a group with nobody left to signal is refused
        // by the system, and that refusal is the answer wanted.
        let killed = crate::os::unix::signal_group(id, crate::os::unix::KILL);
        if !own {
            killed.map_err(LaunchError::System)?;
            if !self.ended(kill_wait).map_err(LaunchError::System)? {
                return Err(LaunchError::NotGone);
            }
        }
        // Collected last. It has ended, so this returns at once.
        let status = self.child.wait().map_err(LaunchError::System)?;
        Ok(Ended {
            code: status.code().map(i64::from),
            signal: status.signal(),
            // A process that was running a moment ago may have ended by itself in the instant
            // before the group was signalled: then it has a code, and Fire's signal is not
            // what ended it.
            forced: !own && status.signal() == Some(crate::os::unix::KILL),
        })
    }
}

/// What was made in Fire for the child's confinement and is set in the child before its
/// program runs: the Landlock rule set on Linux.
#[cfg(target_os = "linux")]
type Prepared = Option<crate::os::landlock::Ruleset>;

/// What was made in Fire for the child's confinement: nothing, on this system.
#[cfg(all(unix, not(target_os = "linux")))]
type Prepared = ();

/// Sets what was prepared in what `command` starts, after the containment.
#[cfg(target_os = "linux")]
fn set(command: &mut std::process::Command, prepared: &Prepared) {
    if let Some(ruleset) = prepared {
        crate::os::landlock::restrict(command, ruleset);
    }
}

/// Nothing was prepared on this system.
#[cfg(all(unix, not(target_os = "linux")))]
#[allow(clippy::trivially_copy_pass_by_ref)] // One signature for every system.
const fn set(_command: &mut std::process::Command, (): &Prepared) {}

/// Linux: the command for the program itself, with the Landlock rule set made for what is
/// asked on this kernel (spec F10, D-F10-66).
#[cfg(target_os = "linux")]
fn confined(
    program: &VerifiedProgram,
    folder: &std::path::Path,
    confine: Confine,
) -> io::Result<(std::process::Command, Confinement, Prepared)> {
    let abi = crate::os::landlock::abi();
    let command = std::process::Command::new(program.path());
    Ok(match crate::confine::landlock_plan(abi, confine) {
        Some(plan) => {
            let ruleset = crate::os::landlock::ruleset(&plan, folder)?;
            (command, plan.applied, Some(ruleset))
        }
        None => (
            command,
            crate::confine::landlock_outcome(abi, confine),
            None,
        ),
    })
}

/// macOS: the program started through the system's sandbox tool under Fire's profile, or
/// directly when nothing is asked or the tool is not there (spec F10, D-F10-67). The tool
/// replaces itself with the program, so the process is the one the containment made.
#[cfg(target_os = "macos")]
fn confined(
    program: &VerifiedProgram,
    folder: &std::path::Path,
    confine: Confine,
) -> io::Result<(std::process::Command, Confinement, Prepared)> {
    use crate::confine::{
        FOLDER_PARAMETER, SANDBOX_DEFINE, SANDBOX_PROFILE, SANDBOX_TOOL, macos_outcome,
        macos_profile,
    };

    let tool = std::path::Path::new(SANDBOX_TOOL).is_file();
    let applied = macos_outcome(confine, tool);
    let command = match macos_profile(confine).filter(|_| tool) {
        Some(profile) => {
            // The profile names the folder as the system resolves it.
            let mut define = std::ffi::OsString::from(format!("{FOLDER_PARAMETER}="));
            define.push(std::fs::canonicalize(folder)?.as_os_str());
            let mut command = std::process::Command::new(SANDBOX_TOOL);
            command
                .arg(SANDBOX_PROFILE)
                .arg(profile)
                .arg(SANDBOX_DEFINE)
                .arg(define)
                .arg(program.path());
            command
        }
        None => std::process::Command::new(program.path()),
    };
    Ok((command, applied, ()))
}

/// Another Unix: nothing to confine with.
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn confined(
    program: &VerifiedProgram,
    _folder: &std::path::Path,
    confine: Confine,
) -> io::Result<(std::process::Command, Confinement, Prepared)> {
    use fire_types::confine::ConfineNote;

    let notes = match confine {
        Confine::Nothing => vec![ConfineNote::NotAsked],
        _ => vec![ConfineNote::NetworkNotOnThisSystem],
    };
    Ok((
        std::process::Command::new(program.path()),
        Confinement::none(notes),
        (),
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_needs_both_the_parent_and_its_windows_job_to_end() {
        // A-F10-61. At the deadline the system still gets one non-blocking check.
        for (ended, members) in [(false, 0), (true, 1)] {
            let result = wait_for_job(
                Duration::ZERO,
                |wait| {
                    assert_eq!(wait, Duration::ZERO);
                    Ok(ended)
                },
                || Ok(members),
            );
            assert!(matches!(result, Err(LaunchError::NotGone)));
        }
        wait_for_job(Duration::ZERO, |_| Ok(true), || Ok(0)).unwrap();

        let mut counts = [1, 0].into_iter();
        wait_for_job(
            Duration::from_secs(30),
            |_| Ok(true),
            || Ok(counts.next().unwrap()),
        )
        .unwrap();
        assert_eq!(counts.next(), None);
    }

    #[test]
    fn a_stop_remembers_what_ended_before_the_job_was_terminated() {
        // A-F10-61. A rejected request is retried. A successful one is only waited for.
        for before in [None, Some(12)] {
            let mut stop = JobStop::Running;
            assert!(stop.request(|| Err(io::Error::other("refused"))).is_err());
            assert_eq!(stop.request(|| Ok(before)).unwrap(), before);
            assert_eq!(stop.request(|| panic!("asked twice")).unwrap(), before);
        }
    }

    /// D-F10-87, the half every system runs: a refusal that is a folder's lack is said as
    /// one — the folder, what it lacks, the fix and the system's code — and any other refusal
    /// stays the system's.
    #[test]
    fn a_folders_lack_is_told_apart_from_the_systems_refusal() {
        let folder = RelPath::new("tmp/run-27").unwrap();
        let lacking = io::Error::other(Lacking {
            lack: FolderLack::SetLabel,
            system: Some(5),
        });
        let error = LaunchError::refused(lacking, &folder);
        assert!(matches!(
            &error,
            LaunchError::Unconfinable {
                folder: found,
                lack: FolderLack::SetLabel,
                system: Some(5),
            } if found == &folder
        ));
        assert_eq!(error.system_code(), Some(5));
        assert_eq!(error.start_error(), None);
        let said = error.to_string();
        for part in ["tmp/run-27", "WRITE_OWNER", "--state-dir"] {
            assert!(said.contains(part), "{said}");
        }

        let plain = LaunchError::refused(io::Error::from_raw_os_error(5), &folder);
        assert!(matches!(plain, LaunchError::Refused(_)));
        assert_eq!(plain.system_code(), Some(5));
        assert_eq!(plain.start_error(), Some(StartError::SpawnRefused));
    }
}
