// SPDX-License-Identifier: Apache-2.0
//! The only module of the crate that calls the operating system directly (spec F10, D-F10-7).
//!
//! Containment, the creation time of a process, its counters, the signals, the exclusive
//! socket option and Linux's Landlock rules have no safe interface in the standard library.
//! The workspace denies unsafe code; the three files of this module allow it, and every use
//! says why it is sound. Nothing
//! above this module sees a raw handle or a pointer, and nothing in it decides anything: it
//! creates, asks, ends and reports.
//!
//! **A process is named by a handle, with one exception.** The launcher names a process by
//! the handle it got when it created it (Windows), or by the standard library's handle to the
//! child it spawned and has not yet collected (Linux, macOS). The exception is
//! `end_if_started_here`, in each file: the one function that takes a process id out of a
//! record on disk, for the reconciliation of D-F10-21. It ends a process only when three
//! things hold together — it exists, its creation time is the recorded one, and its program
//! is the recorded file — and on any other finding it touches nothing. There is no lookup by
//! name, by port or by window anywhere.

use std::path::Path;

#[cfg(target_os = "linux")]
pub(crate) mod landlock;
#[cfg(unix)]
pub(crate) mod unix;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(unix)]
pub(crate) use unix as host;
#[cfg(windows)]
pub(crate) use windows as host;

/// What the system's counters say one process holds. A figure is `None` when the system does
/// not offer the counter or refused it; it is never nought for that reason.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counters {
    /// Memory in physical memory now, pages backed by a file included, in bytes.
    pub(crate) resident_bytes: Option<u64>,
    /// The highest value of the above since the process started, in bytes.
    pub(crate) resident_peak_bytes: Option<u64>,
    /// Memory only this process holds, in bytes.
    pub(crate) private_bytes: Option<u64>,
    /// Processor time used since it started, all threads together, in milliseconds.
    pub(crate) cpu_ms: Option<u64>,
}

/// The name of the system counter each figure of [`Counters`] is read from on one system.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CounterNames {
    pub(crate) resident_bytes: &'static str,
    pub(crate) resident_peak_bytes: &'static str,
    pub(crate) private_bytes: &'static str,
    pub(crate) cpu_ms: &'static str,
}

/// The processor time of the whole machine so far, all logical processors together, in a
/// unit of the system's own: what was idle, and all of it. Only differences mean anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MachineTime {
    pub(crate) idle: u64,
    pub(crate) total: u64,
}

/// What the process id of a record turned out to name (spec F10, D-F10-21).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Recorded {
    /// No running process has the id.
    NoProcess,
    /// A process has the id, and it was created at another time: the id was given out again.
    AnotherCreationTime,
    /// A process has the id and the creation time, and runs another program.
    AnotherProgram,
    /// A process has the id, and the system would not say when it was created or what it
    /// runs. It is not known to be Fire's, so it is not touched.
    Unreadable,
    /// All three held: it was a process Fire started, and it has been ended.
    Ended,
    /// All three held, it was told to end, and the system has not reported it gone.
    NotGone,
}

/// Whether two paths name one file. Both must exist: a path that cannot be resolved names
/// nothing, and so is the same as nothing.
pub(crate) fn same_file(one: &Path, other: &Path) -> bool {
    match (std::fs::canonicalize(one), std::fs::canonicalize(other)) {
        (Ok(one), Ok(other)) => one == other,
        _ => false,
    }
}

/// Registers the handler that sets [`crate::interrupt::ASKED`]. Registering it twice is
/// harmless.
pub(crate) fn watch_for_end() -> std::io::Result<()> {
    #[cfg(windows)]
    {
        windows::watch_for_end()
    }
    #[cfg(unix)]
    {
        unix::watch_for_end()
    }
}

/// Asks the child process `id` to end, as the system would.
pub(crate) fn ask_to_end(id: u32) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        windows::ask_to_end(id)
    }
    #[cfg(unix)]
    {
        unix::ask_to_end(id)
    }
}
