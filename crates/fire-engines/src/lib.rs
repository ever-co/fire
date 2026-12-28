// SPDX-License-Identifier: Apache-2.0
//! Starts, contains and ends the programs Fire runs (spec F10).
//!
//! This crate knows what a process, a signal and a log are. It knows no engine: not a name,
//! not an option, not a route, not a line of any program's output (D-F10-6). What to start is
//! data that reaches it from a signed release, through the crates that call it.
//!
//! Built so far — the launcher half of the crate:
//!
//! - [`VerifiedProgram`]: a program that was checked against its unpack manifest. It is the
//!   only thing [`launch`] accepts, and it is used up by one launch: a path alone starts
//!   nothing, and neither does yesterday's check (D-F10-5, D-F10-10).
//! - [`launch`]: the one launcher. The arguments are an array, the environment is built from
//!   nothing ([`env`]), there is no input, the output is captured through the redactor and
//!   bounded, and the process is contained **when it is created** (D-F10-11).
//! - [`Child`]: the handle. Everything that ends a process goes through it, so nothing can be
//!   ended that this crate did not start (D-F10-20).
//!
//! And the supervisor half:
//!
//! - [`Supervisor`]: instances of service definitions — registered, started in the ten steps
//!   of the spec, watched, started again within their limit, stopped, and cleaned up after a
//!   Fire that could not see itself end. It needs the state root's held lock (D-F10-4).
//! - [`net`]: the port Fire chooses, a taken port told from a crash, and the loopback
//!   listener no second program can bind beside (D-F10-12, D-F10-28).
//! - The measurements: what a process holds, what the machine was doing over a window, and
//!   what one start cost — each figure with its source, and nothing where the system gave
//!   nothing (D-F10-23 to D-F10-25).
//!
//! Calls to the operating system are in the module `os` and nowhere else (D-F10-7); the
//! standard library's process type is named in `launch` and nowhere else (D-F10-5).

pub mod account;
pub mod confine;
pub mod containers;
pub mod env;
pub mod interrupt;
mod launch;
mod limits;
pub mod liveness;
mod log;
pub mod net;
mod os;
mod probe;
mod program;
mod reconcile;
mod record;
mod sample;
pub mod sockets;
mod supervisor;

pub use account::{EngineAccount, RecordingAccount, RunAs, StepAccount, StepReads, SystemAccount};
pub use confine::Confine;
pub use containers::{ContainerCalls, ContainerStart, Mount};
/// What the supervisor reads of system memory before a start (spec F10, D-F10-14): a reader
/// handed to [`Supervisor::read_memory_with`] answers in it.
pub use fire_probe::SystemMemory;
pub use launch::{Capture, Child, Exit, LaunchError, LaunchSpec, launch};
pub use limits::Limits;
pub use log::Captured;
pub use probe::{
    AnswerSeen, FormValue, NotSeen, RequestBody, ask_for_body, body_holds, form, holds,
};
pub use program::{
    Difference, FolderCheck, MANIFEST, Mismatch, VerifiedProgram, VerifyError, manifest_above,
    verify_file, verify_folder,
};
pub use reconcile::{Found, Reconciliation};
pub use sample::{LoadMark, MachineLoad, machine_load, machine_window};
pub use supervisor::{
    CardProcesses, DeviceMemoryReader, DeviceReader, FirewallReader, MoveReason, Purpose,
    ReleaseFiles, Released, Started, Supervisor, SupervisorError, Upstream, VULKAN_LAYERS_OFF,
};
