// SPDX-License-Identifier: Apache-2.0
//! What the executor is handed, and the bounds of the mechanism (spec F04, D-F04-21,
//! D-F04-30, D-F04-39).
//!
//! Everything here is a shape and nothing here acts: these are the traits a run gives the
//! executor, in the half of the crate that links neither a process nor the network, so that a
//! simulated executor and the real one are two implementations of one trait and a recorder
//! kept in memory can stand where the run's files will.
//!
//! **This crate holds no handle on the journal.** The run's memory has one writer, the
//! [`Recorder`] it is lent, and the executor calls it in one order: the step, the inverse, the
//! ownership line, then the effect, then the result. A recorder that cannot write stops the
//! run where it stands: nothing is done that could not be written down first.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use fire_kb::Facts;
use fire_types::action::{Action, ActionBody, ActionOutcome, Grants};
use fire_types::{
    ActionCode, BeforeState, Object, OwnedKind, OwnershipChange, RestartBy, RunId, UndoAction,
    UndoRecord,
};

/// The limits of the recipe engine, with the defaults of D-F04-39.
///
/// None of these says anything about an engine, a model or a machine: each bounds what
/// Fire's own code does with a recipe. They are one value, so that a test can tighten one and
/// nothing reads a second copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// How often one step may be run again after it failed. Past it a `retry` is no longer
    /// eligible.
    pub retries_per_step: u32,
    /// Seconds a `run` step that states no `timeout_s` may run.
    pub run_timeout_default_s: u32,
    /// Bytes of captured output kept per step: the first half and the last half.
    pub log_bytes: u64,
    /// The most entries an archive may hold.
    pub unpack_entries: u64,
    /// Unpacked bytes over the pin's `bytes`, used only while a pin states no unpacked size.
    pub unpack_ratio: u64,
    /// The most memory one compressed stream of an archive may ask to be decoded with: a
    /// zstd frame's window, an xz block's dictionary. A stream that asks for more is refused
    /// before anything is set aside for it (D-F04-90).
    pub unpack_window_bytes: u64,
    /// The most bytes a tarball may hold after its end-of-archive blocks: the zeros that pad
    /// its last record. More, or any that is not nought, is refused (D-F04-90).
    pub unpack_trailing_bytes: u64,
    /// Bytes an `http_check` reads of an answer.
    pub check_body_bytes: u64,
    /// Characters a captured first match is cut to.
    pub capture_chars: usize,
    /// How many combinations of parameter values one path is checked for when a recipe is
    /// checked. A path with more is refused rather than checked in part (D-F04-48).
    pub path_combinations: usize,
    /// How long a `wait` sleeps between two readings of its condition, and so how soon it
    /// sees a cancel (D-F04-51).
    pub wait_poll: Duration,
    /// How long an `http_check` waits for the instance to take its connection.
    pub check_connect: Duration,
    /// How long an `http_check` waits for the whole answer. The longest thing a check asks
    /// for is a first generation after a load, which is what a definition's own proof is
    /// given.
    pub check_total: Duration,
    /// Seconds a tool may take to build a Python environment: an installer's bound, because it
    /// fetches packages (D-F04-163).
    pub env_build_timeout_s: u32,
    /// How long the executor waits at a time for a load or an unload the run's own endpoint
    /// asks, while a client of the endpoint runs on a thread of its own (spec F09, D-F09-125):
    /// how soon it sees that the client is done.
    pub ask_slice: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            retries_per_step: 2,
            run_timeout_default_s: 120,
            log_bytes: 1 << 20,
            unpack_entries: 100_000,
            unpack_ratio: 50,
            unpack_window_bytes: 1 << 28,
            unpack_trailing_bytes: 1 << 20,
            check_body_bytes: 1 << 20,
            capture_chars: 200,
            path_combinations: 4096,
            wait_poll: Duration::from_millis(100),
            check_connect: Duration::from_secs(5),
            check_total: Duration::from_secs(600),
            env_build_timeout_s: 1800,
            ask_slice: Duration::from_millis(20),
        }
    }
}

/// The most characters a user name a `linger` step names may have: the system's own bound on an
/// account's name, as the knowledge base's rule states it (its D-K04-12; spec F04, D-F04-142).
pub(crate) const ACCOUNT_CHARS: usize = 32;

/// The flag that stops a run (D-F04-30). It is read between actions and inside every wait an
/// action can sit in: between two blocks of a download, between two entries of an archive,
/// between two readings of a condition.
#[derive(Debug, Default)]
pub struct Cancel(AtomicBool);

impl Cancel {
    /// A flag that is not set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks the run to stop. It stops clean: the action in hand ends as a failed one does,
    /// with the result `cancelled`.
    pub fn set(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether the run was asked to stop.
    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// The flag itself, for the store and the download, which read it between blocks.
    pub const fn flag(&self) -> &AtomicBool {
        &self.0
    }
}

/// What an action reports while it works. Each call reads no line of the journal, so it
/// carries no `seq` of its own; a method that is not overridden does nothing.
pub trait Progress {
    /// A download is this far: `done` of `total` bytes, for the action at position `n`.
    fn bytes(&mut self, n: u32, done: u64, total: u64) {
        let _ = (n, done, total);
    }

    /// An unpack has written this many entries, for the action at position `n`.
    fn entries(&mut self, n: u32, done: u64) {
        let _ = (n, done);
    }
}

/// A progress nobody listens to.
#[derive(Debug, Clone, Copy, Default)]
pub struct Silent;

impl Progress for Silent {}

/// The run's memory could not be written, so the run stopped where it stood. Nothing was
/// done after the write that failed: no effect, no clean-up, no further line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped {
    /// What the recorder said.
    pub reason: String,
}

/// The writer of a run's memory: its journal, its undo log and the ownership manifest
/// (D-F04-21). F09 owns the one over the run's files; the executor is lent it and calls it in
/// this order for one action — `started`, `undo`, `owned`, the effect, `finished`.
///
/// Each call must be on the disk before it returns. An `Err` means it is not, and the
/// executor then stops without doing anything more.
pub trait Recorder {
    /// Write 1, the journal line `step`: the action, its class, and in `outputs` what it is
    /// about to do, as identifiers. Returns the line's `seq`.
    fn started(&mut self, action: &Action, outputs: Object) -> Result<u64, String>;

    /// The `seq` the next undo record will be given. What a `write_file` replaced is copied
    /// under that number before the record that names the copy is written.
    fn next_undo(&self) -> u64;

    /// Write 2, the undo record: the inverse of the effect and the state before it, written
    /// **before** the effect. `journal_seq` is the `seq` `started` returned. Returns the
    /// record as it was numbered.
    fn undo(
        &mut self,
        action: &Action,
        journal_seq: u64,
        inverse: UndoAction,
        before: Option<BeforeState>,
    ) -> Result<UndoRecord, String>;

    /// Write 3, the ownership line: what the action is about to create or change, or — from
    /// an inverse — what was removed or put back. A path inside the state root is relative to
    /// it.
    fn owned(
        &mut self,
        kind: OwnedKind,
        target: &str,
        change: OwnershipChange,
    ) -> Result<(), String>;

    /// Write 5, the journal line `result`: how the action ended, how long it took, its
    /// outputs, and the undo record of its effect when it has one.
    fn finished(&mut self, action: &Action, outcome: &ActionOutcome) -> Result<(), String>;

    /// A journal line `undo` for a record whose inverse the executor applied itself: the
    /// record of an action that failed, or of one a resume found in doubt.
    fn reverted(&mut self, record: &UndoRecord) -> Result<(), String>;

    /// Moves the run into `state` before the action in hand: a state that carries no
    /// action of the list but has work of the run's own, the benchmark's (spec F09,
    /// D-F09-68). A recorder that keeps no states does nothing.
    fn enter(&mut self, state: fire_types::RunState) -> Result<(), String> {
        let _ = state;
        Ok(())
    }

    /// One note in the journal with outputs of the caller's: what that work did. A recorder
    /// that keeps no journal does nothing.
    fn note(&mut self, outputs: Object, message: &str) -> Result<(), String> {
        let _ = (outputs, message);
        Ok(())
    }

    /// Replaces one document of the state root whole, as an effect of the run that is no
    /// action of its list (spec F04, D-F04-70): the `step` line, a copy of what was there, the
    /// undo record `restore_file`, the ownership line, the effect `make` makes, the `result`
    /// line — the five writes of D-F04-21, in their order. `outputs` go on both journal lines.
    ///
    /// The outer `Err`: the run's memory could not be written, and the run stops. The inner
    /// one: `make` did not make the effect; the record is closed by its inverse, the `result`
    /// line says `failed` with why, and the run goes on. A recorder that keeps no files
    /// refuses before anything is made.
    fn replace(
        &mut self,
        step: &fire_types::StepRef,
        relative: &str,
        outputs: Object,
        make: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Result<(), String>, String> {
        let _ = (step, relative, outputs, make);
        Err("this recorder keeps no files, so nothing is replaced".to_owned())
    }
}

/// Something that carries one action out. The real executor is one implementation; a
/// simulated one, for a harness that plans and never touches a machine, is another.
pub trait Effects {
    /// Carries `action` out against `grants`, recording through `recorder`.
    ///
    /// An action above what was approved, or one whose consent was not given, is refused
    /// before its first record: nothing is written and nothing is fetched (D-F04-19). `Err`:
    /// the recorder could not write, and the run stops.
    fn apply(
        &mut self,
        action: &Action,
        grants: &Grants,
        recorder: &mut dyn Recorder,
        cancel: &Cancel,
        progress: &mut dyn Progress,
    ) -> Result<ActionOutcome, Stopped>;
}

/// The facts as they are **now**: the machine profile, the plan and what is installed, read
/// again each time they are asked for. A `probe` reads them once and a `wait` until its
/// condition holds; neither may be answered from a reading made when the plan was.
pub trait FactsNow {
    /// The facts, read now.
    fn read(&mut self) -> Box<dyn Facts + '_>;
}

/// How one action that needs an administrator ended, as the helper's ledger says (spec F04,
/// D-F04-74).
#[derive(Debug, Clone, PartialEq)]
pub enum Elevated {
    /// The helper wrote its lines for the request: the last one's event, code and detail.
    Ended {
        /// What happened.
        line: fire_types::helper::LedgerEvent,
        /// Why it was refused or failed. `None`: it was not.
        code: Option<ActionCode>,
        /// In a sentence. `None`: the event says it all.
        detail: Option<String>,
    },
    /// The person declined the system's prompt: nothing of the action happened.
    Declined,
    /// No prompt could be shown here, or the helper is not installed: why.
    Unavailable(String),
}

/// The way to `fire-helper` (spec F04, D-F04-72 … D-F04-77). The executor never links the
/// helper: the command line hands it an implementation that starts the binary the system's
/// way and reads its ledger, and a test hands it the helper's library over a fake system.
pub trait Elevation {
    /// What `body` would change, read now as the user: the `before` of its undo record. The
    /// helper reads it again and refuses when it differs.
    fn before(&self, body: &ActionBody) -> Result<Option<BeforeState>, String>;

    /// Hands the helper the request written at `request` and answers what its ledger then
    /// says of the effect `(run_id, journal_seq)`.
    ///
    /// Before it starts a program that asks the person for an administrator, it tells `asking`
    /// how the person is asked (spec F04, D-F04-148): once per program, and not at all when
    /// nobody is asked. An `Err` from `asking` — the run could not write that down — stops it
    /// before anything is started, with [`Elevated::Unavailable`].
    fn ask(
        &self,
        request: &std::path::Path,
        run_id: RunId,
        journal_seq: u64,
        asking: &mut dyn FnMut(fire_types::ElevationPrompt) -> Result<(), String>,
    ) -> Elevated;
}

/// A setting in the person's own profile — class S2: `user_env`, `launchd_env`, a registry
/// value under the person's hive — changed by Fire as the person (spec F04, D-F04-110). It is
/// never sent to the helper, which refuses anything below S3. The command line hands the
/// executor one over the system layer the helper uses, running in Fire's own process; a test
/// hands it one over a system kept in memory.
pub trait Personal {
    /// What `body` would change, read now: the `before` of its undo record.
    fn before(&self, body: &ActionBody) -> Result<Option<BeforeState>, String>;

    /// Makes the change `body` states.
    fn set(&self, body: &ActionBody) -> Result<(), String>;

    /// Puts back what `before` says was there: the setting `setting` (as the undo record
    /// spells it) and `key`; a setting that was not there is taken out.
    fn restore(&self, setting: &str, key: &str, before: Option<&BeforeState>)
    -> Result<(), String>;
}

/// How a container a step ran ended (spec F04, D-F04-131).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContainerEnd {
    /// It ended by itself: the exit code the runtime reports (absent: none it could tell), and
    /// what it wrote.
    Exited {
        /// The exit code. Absent is never `0`.
        code: Option<i64>,
        /// What it wrote, as the runtime kept it.
        output: Vec<u8>,
    },
    /// Its time ran out, and the runtime was asked to end it.
    TimedOut,
    /// The run was cancelled, and the runtime was asked to end it.
    Cancelled,
}

/// What memory is free now, as the supervisor a run opens reads it before each start (spec F10,
/// D-F10-140; spec F09, D-F09-164). A run handed none reads the probe's; the development
/// stand-in of the operating system hands its own, so that a test says what is free without
/// touching the machine's memory.
pub trait FreeMemory {
    /// The system's installed and available memory, in bytes, each `None` where the reading
    /// gave none — which is neither enough nor too little.
    fn system(&self) -> (Option<u64>, Option<u64>);
    /// Each card's free memory, by its stable id. A card not listed is unknown; `Err` is a
    /// reading that gave nothing at all.
    fn cards(&self) -> Result<std::collections::BTreeMap<String, u64>, String>;
}

/// The way to a container runtime (spec F04, D-F04-131): the runtime's own program, taken from
/// the probe's table — never from the search path, never from a document — and handed argument
/// arrays. The command line hands the executor the real one; a test hands it one that records
/// every call. No test starts a runtime.
pub trait Containers {
    /// The digest the runtime holds for the image `reference` (`<image>@sha256:<digest>`).
    /// `None`: it holds none.
    fn holds(
        &self,
        runtime: fire_types::ContainerRuntime,
        reference: &str,
    ) -> Result<Option<String>, String>;

    /// Pulls the image `reference`, by its digest.
    fn pull(&self, runtime: fire_types::ContainerRuntime, reference: &str) -> Result<(), String>;

    /// Removes the image `reference`; one that is not there is no failure.
    fn remove_image(
        &self,
        runtime: fire_types::ContainerRuntime,
        reference: &str,
    ) -> Result<(), String>;

    /// Starts the container `name` with the argument array `args` (the words after the runtime's
    /// program, `run` first), watches it until it ends, `timeout` passes or `cancel` is set —
    /// ending it through the runtime then, and waiting until the runtime reports it gone — and
    /// says how it ended.
    fn run(
        &self,
        runtime: fire_types::ContainerRuntime,
        named: (&str, &[String]),
        timeout: Duration,
        cancel: &Cancel,
    ) -> Result<ContainerEnd, String>;

    /// The digest of the image the container `name` was made from. `None`: there is no such
    /// container.
    fn exists(
        &self,
        runtime: fire_types::ContainerRuntime,
        name: &str,
    ) -> Result<Option<String>, String>;

    /// Removes the container `name`, ending it first; one that is not there is no failure.
    fn remove(&self, runtime: fire_types::ContainerRuntime, name: &str) -> Result<(), String>;

    /// Starts the container `name` with the argument array `args` (the words after the runtime's
    /// program, `run` first and the runtime's own detach among them) and says the runtime's id
    /// of it once it has started; it is not watched (spec F04, D-F04-150; F10, D-F10-81).
    ///
    /// `secrets` are the variables `args` names without a value, each with its value: set in the
    /// environment of this one call of the runtime's program and written nowhere, a refusal's
    /// sentence included (F10, D-F10-132).
    fn run_detached(
        &self,
        runtime: fire_types::ContainerRuntime,
        named: (&str, &[String]),
        secrets: &[(&str, &str)],
    ) -> Result<String, String>;

    /// The container `name` as the runtime reports it. `None`: there is no such container.
    fn inspect(
        &self,
        runtime: fire_types::ContainerRuntime,
        name: &str,
    ) -> Result<Option<InspectedContainer>, String>;

    /// Asks the runtime to stop the container `name`, waiting at most `grace` before it ends it,
    /// and until the runtime reports it ended. One that is not there is no failure.
    fn stop(
        &self,
        runtime: fire_types::ContainerRuntime,
        name: &str,
        grace: Duration,
    ) -> Result<(), String>;

    /// The names of every container carrying the label `label` (`key=value`), running or not.
    fn list(
        &self,
        runtime: fire_types::ContainerRuntime,
        label: &str,
    ) -> Result<Vec<String>, String>;
}

/// A container as the runtime reports it (spec F04, D-F04-150): the type is `fire-types`', so
/// that a supervisor reads the same answer (F10, D-F10-101).
pub use fire_types::service::InspectedContainer;

/// What carries out a variant's own `rollback` steps when an undo reaches the record
/// `rollback { recipe, variant }` (spec F04, D-F04-132). It reads the run's approved list again,
/// compares it with the digest the plan recorded, and carries that variant's actions of phase
/// `rollback` out through the paths a run uses, writing their `step` and `result` lines and no
/// undo record. The command line hands the undo one over the run's files; a test hands it one
/// over a list it resolved itself.
pub trait RollBack {
    /// Carries out the steps `record` names. `Err`: why they were not all carried out — the
    /// record then stays open, and a later undo tries again.
    fn roll_back(&self, record: &UndoRecord) -> Result<(), String>;
}

/// The machine's side of waiting for a restart (spec F04, D-F04-84): which boot this is, and
/// the one-shot resume hook in the person's own profile. The command line hands the executor
/// the real one (`fire-helper`'s); a test hands it one kept in memory.
pub trait Waiting {
    /// The identity of this boot: it changes when, and only when, the machine restarts.
    fn boot(&self) -> Result<String, String>;

    /// Sets the resume hook of `run`. `Ok(false)`: this session has no place a hook runs from,
    /// which is said and is no failure — `fire setup` carries the run on either way.
    fn set_hook(&self, run: RunId) -> Result<bool, String>;

    /// Clears the resume hook of `run`; nothing to clear is no failure.
    fn clear_hook(&self, run: RunId) -> Result<(), String>;

    /// Who restarts the machine, when the command said (spec F19, D-F19-16): written beside the
    /// wait. Under [`RestartBy::Controller`] no hook is set in a person's profile — the wait says
    /// `hook: service`, and Fire's service or the controller carries the run on. `None`: not said.
    fn restart_by(&self) -> Option<RestartBy> {
        None
    }
}

/// The machine's side of waiting, with who restarts it (spec F19, D-F19-16): the boot and the
/// hooks are `waiting`'s; the restart is `by`'s.
pub struct Restarts<'a> {
    /// The boot and the person's hooks.
    pub waiting: &'a dyn Waiting,
    /// Who restarts the machine.
    pub by: RestartBy,
}

impl Waiting for Restarts<'_> {
    fn boot(&self) -> Result<String, String> {
        self.waiting.boot()
    }

    fn set_hook(&self, run: RunId) -> Result<bool, String> {
        self.waiting.set_hook(run)
    }

    fn clear_hook(&self, run: RunId) -> Result<(), String> {
        self.waiting.clear_hook(run)
    }

    fn restart_by(&self) -> Option<RestartBy> {
        Some(self.by)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_table_of_the_spec() {
        let limits = Limits::default();
        assert_eq!(limits.retries_per_step, 2);
        assert_eq!(limits.run_timeout_default_s, 120);
        assert_eq!(limits.log_bytes, 1_048_576);
        assert_eq!(limits.unpack_entries, 100_000);
        assert_eq!(limits.unpack_ratio, 50);
        assert_eq!(limits.check_body_bytes, 1_048_576);
        assert_eq!(limits.capture_chars, 200);
        assert_eq!(limits.wait_poll, Duration::from_millis(100));
    }

    #[test]
    fn a_cancel_is_set_once_and_stays_set() {
        let cancel = Cancel::new();
        assert!(!cancel.is_set());
        cancel.set();
        assert!(cancel.is_set());
        assert!(cancel.flag().load(Ordering::SeqCst));
    }
}
