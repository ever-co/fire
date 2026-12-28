// SPDX-License-Identifier: Apache-2.0
//! Being asked to end (spec F10, D-F10-21; spec F12, D-F12-50).
//!
//! Whoever holds a supervisor has to stop its engines in order when the program is asked to
//! end: on an interrupt, on a termination signal, and when its console closes. The system
//! tells a program so through a handler, and a handler may do almost nothing. So the handler
//! of this crate does one thing — it sets a flag — and the program reads the flag on a thread
//! of its own and does the work there.
//!
//! The handler itself is the system's business and lives in `os`, with everything else of
//! this crate that the system needs told in its own words.

use std::io;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set by the system's handler, and by [`request`]: the program was asked to end.
pub(crate) static ASKED: AtomicBool = AtomicBool::new(false);
/// Set by [`finished`]: the orderly stop is over, and the program may be ended.
pub(crate) static FINISHED: AtomicBool = AtomicBool::new(false);

/// Begins to watch for the program being asked to end, and returns the flag that says it
/// was. Until this is called, an interrupt ends the program as the system ends any.
///
/// The flag is set on an interrupt and a termination signal; on Windows also on a break
/// event and when the console closes, the user logs off or the system shuts down; elsewhere
/// also when the terminal hangs up. It is never cleared: a program is asked to end once.
pub fn watch() -> io::Result<&'static AtomicBool> {
    crate::os::watch_for_end()?;
    Ok(&ASKED)
}

/// Asks this program to end, as the system's handler would: the flag [`watch`] returned is set,
/// and whoever reads it ends the program in order. It is how a program that has no console to
/// send an interrupt to is asked to end by one that may ask it — `fire serve`'s local API, for
/// the holder of its admin token (spec F12, `AR-F12-F16-1`).
pub fn request() {
    ASKED.store(true, Ordering::SeqCst);
}

/// Says that the orderly stop is over. On Windows the system ends a program whose console
/// closed as soon as its handler returns, so that handler waits — a bounded time — for this.
/// Elsewhere nothing waits for it.
pub fn finished() {
    FINISHED.store(true, Ordering::SeqCst);
}

/// Asks a program this one started to end, as the system would ask it: a break event on
/// Windows, where the child must have been started as the leader of a process group of its
/// own and shares this program's console; the termination signal elsewhere.
///
/// It takes the handle and not a number, so that it can only be used on a child the caller
/// started and has not yet waited for.
pub fn ask(child: &Child) -> io::Result<()> {
    crate::os::ask_to_end(child.id())
}
