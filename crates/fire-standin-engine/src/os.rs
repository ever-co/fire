// SPDX-License-Identifier: Apache-2.0
//! The one call to the operating system the stand-in engine makes: refusing a request to end.
//!
//! The standard library offers no way to ignore a signal or a console event, and the tests of
//! a stop need a program that does exactly that. The workspace denies unsafe code; this module
//! allows it for the two declarations below and says why each call is sound. The program is
//! never shipped.
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicU32, Ordering};

/// How many requests to end this process has swallowed since [`ignore_stop`].
static SWALLOWED: AtomicU32 = AtomicU32::new(0);

/// How many requests to end this process has swallowed: what a test waits for, to know that
/// an asking arrived and was ignored, where "still there after a while" would be a length of
/// time in which nothing happened.
pub(crate) fn swallowed() -> u32 {
    SWALLOWED.load(Ordering::SeqCst)
}

/// Makes this process ignore a request to end. Returns whether the system accepted that.
#[cfg(windows)]
pub(crate) fn ignore_stop() -> bool {
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
    }

    /// Says "handled" to every console event, so that the default handler, which would end
    /// the process, is never reached, and counts it.
    unsafe extern "system" fn swallow(_event: u32) -> i32 {
        SWALLOWED.fetch_add(1, Ordering::SeqCst);
        1
    }

    // SAFETY: the declaration above matches the documented signature of the system function.
    // The handler is a plain function that lives as long as the program, adds one to a counter
    // any thread may add to, and cannot unwind.
    unsafe { SetConsoleCtrlHandler(Some(swallow), 1) != 0 }
}

/// Makes this process ignore a request to end. Returns whether the system accepted that.
#[cfg(unix)]
pub(crate) fn ignore_stop() -> bool {
    use std::ffi::c_int;

    unsafe extern "C" {
        fn signal(signal: c_int, handler: usize) -> usize;
    }

    /// Counts a signal and does nothing else, so the process goes on as if it had not come.
    extern "C" fn swallow(_signal: c_int) {
        SWALLOWED.fetch_add(1, Ordering::SeqCst);
    }

    /// The interrupt and the termination signal, numbered alike on Linux and macOS.
    const ASKS: [c_int; 2] = [2, 15];
    /// The value the function returns when it refused.
    const REFUSED: usize = usize::MAX;

    let handler = swallow as extern "C" fn(c_int) as usize;
    ASKS.iter().all(|ask| {
        // SAFETY: the declaration matches the C library's `signal`, which on Linux and macOS
        // keeps the handler in place and restarts the call a signal interrupted. The handler
        // lives as long as the program and only adds one to a counter: it takes no lock and
        // allocates nothing, which is all that may run in a signal's context.
        unsafe { signal(*ask, handler) != REFUSED }
    })
}
