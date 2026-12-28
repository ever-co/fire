// SPDX-License-Identifier: Apache-2.0
//! `fire-launch.exe --service-control`: the Windows service `EverFire` (spec F17, D-F17-69).
//!
//! The service control manager starts the launcher and expects it to connect, say it is
//! starting, then that it runs, and to answer a stop. `fire.exe` is a console program that does
//! none of that, so the launcher does it for it: it starts the `fire.exe` beside it with the rest
//! of its arguments, says it runs, and on a stop runs `fire.exe stop --scope system`, waits for
//! the server to end — ending it after [`STOP_WAIT_SECONDS`] if it has not — and says it
//! stopped, with the server's code. The order of the states is `states.rs`'s, tested on every
//! system; this module is only the calls, and with `contain.rs` one of the two places in this
//! crate that allow unsafe code, because the service control manager is reached through the
//! system's C functions.

#![allow(unsafe_code)]

use std::ffi::OsString;
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::System::Services::{
    RegisterServiceCtrlHandlerExW, SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP,
    SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING,
    SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE,
    SERVICE_STOP_PENDING, SERVICE_STOPPED, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
    SetServiceStatus, StartServiceCtrlDispatcherW,
};
use windows::core::{PCWSTR, PWSTR};

use crate::states::{self, Event, Phase, STOP_WAIT_SECONDS};

/// The service's name, as it was registered (D-F17-68).
const SERVICE: &str = "EverFire";
/// `NO_ERROR`.
const NO_ERROR: u32 = 0;
/// `ERROR_CALL_NOT_IMPLEMENTED`: a control this service does not take.
const ERROR_CALL_NOT_IMPLEMENTED: u32 = 120;
/// How long a pending state may last before the service control manager gives up, in ms.
const WAIT_HINT_MS: u32 = 35_000;

/// The arguments `fire.exe` is started with.
static ARGUMENTS: OnceLock<Vec<OsString>> = OnceLock::new();
/// The handle the service's status is reported through, as a number: a handle is not `Sync`.
static STATUS: AtomicUsize = AtomicUsize::new(0);
/// The server, while it runs.
static SERVER: Mutex<Option<Child>> = Mutex::new(None);
/// The phase reported last, and its check point.
static PHASE: Mutex<(Phase, u32)> = Mutex::new((Phase::StartPending, 0));
/// Whether a stop was asked already.
static STOPPING: AtomicBool = AtomicBool::new(false);
/// The server's exit code, which the launcher exits with too.
static EXIT: AtomicI32 = AtomicI32::new(0);

/// Connects to the service control manager and runs the service until it stops. Exits 2 when
/// the launcher was not started by the service control manager.
pub(crate) fn run(arguments: Vec<OsString>) -> i32 {
    let _ = ARGUMENTS.set(arguments);
    let mut name = wide(SERVICE);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: PWSTR(name.as_mut_ptr()),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: the table ends with an empty entry, as the function requires, and it and the name
    // it points to live until the function returns, which is when the service has stopped.
    match unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } {
        Ok(()) => EXIT.load(Ordering::SeqCst),
        Err(_) => 2,
    }
}

/// The text as the system's wide strings, ended by a zero.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The service's main function, which the service control manager calls on a thread of its own.
unsafe extern "system" fn service_main(_count: u32, _arguments: *mut PWSTR) {
    let name = wide(SERVICE);
    // SAFETY: the name is a zero-ended wide string that lives through the call; the handler is
    // a function of this module with the signature the system expects; no context is passed.
    let Ok(handle) =
        (unsafe { RegisterServiceCtrlHandlerExW(PCWSTR(name.as_ptr()), Some(handler), None) })
    else {
        return;
    };
    STATUS.store(handle.0 as usize, Ordering::SeqCst);
    report(Phase::StartPending, 0);

    let arguments = ARGUMENTS.get().cloned().unwrap_or_default();
    let Ok(child) = crate::fire_command(&arguments).and_then(|mut command| command.spawn()) else {
        EXIT.store(2, Ordering::SeqCst);
        advance(Event::NotStarted, 2);
        return;
    };
    *SERVER.lock().unwrap_or_else(PoisonError::into_inner) = Some(child);
    advance(Event::Started, 0);

    // Until the server ends, by itself or because it was asked to.
    let code = loop {
        if let Some(code) = ended() {
            break code;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    EXIT.store(code, Ordering::SeqCst);
    advance(Event::Ended, code);
}

/// The server's exit code once it has ended.
fn ended() -> Option<i32> {
    let mut server = SERVER.lock().unwrap_or_else(PoisonError::into_inner);
    let child = server.as_mut()?;
    match child.try_wait() {
        Ok(Some(status)) => Some(status.code().unwrap_or(1)),
        Ok(None) => None,
        Err(_) => Some(1),
    }
}

/// What the service control manager asks.
unsafe extern "system" fn handler(
    control: u32,
    _event: u32,
    _data: *mut core::ffi::c_void,
    _context: *mut core::ffi::c_void,
) -> u32 {
    match control {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            if !STOPPING.swap(true, Ordering::SeqCst) {
                advance(Event::StopAsked, 0);
                std::thread::spawn(stop);
            }
            NO_ERROR
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR,
        _ => ERROR_CALL_NOT_IMPLEMENTED,
    }
}

/// Asks the server to end as `fire stop` does, then waits for it, and ends it when it has not
/// ended in time.
fn stop() {
    let arguments = ARGUMENTS.get().cloned().unwrap_or_default();
    if let Ok(mut command) = crate::fire_command(&states::stop_arguments(&arguments)) {
        let _ = command.status();
    }
    let deadline = Instant::now() + Duration::from_secs(STOP_WAIT_SECONDS);
    while Instant::now() < deadline {
        if ended().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    if let Some(child) = SERVER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        let _ = child.kill();
    }
}

/// Moves to the phase after `event`, when it is one, and reports it with `code`.
fn advance(event: Event, code: i32) {
    let phase = PHASE.lock().unwrap_or_else(PoisonError::into_inner).0;
    if let Some(after) = states::next(phase, event) {
        report(after, code);
    }
}

/// Tells the service control manager the service is in `phase`.
fn report(phase: Phase, code: i32) {
    let checkpoint = {
        let mut current = PHASE.lock().unwrap_or_else(PoisonError::into_inner);
        let checkpoint = if current.0 == phase { current.1 + 1 } else { 0 };
        *current = (phase, checkpoint);
        checkpoint
    };
    let (win32, specific) = states::exit_codes(code);
    let pending = matches!(phase, Phase::StartPending | Phase::StopPending);
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state_of(phase),
        dwControlsAccepted: if states::accepts_stop(phase) {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: if phase == Phase::Stopped { win32 } else { 0 },
        dwServiceSpecificExitCode: if phase == Phase::Stopped { specific } else { 0 },
        dwCheckPoint: if pending { checkpoint + 1 } else { 0 },
        dwWaitHint: if pending { WAIT_HINT_MS } else { 0 },
    };
    let handle = SERVICE_STATUS_HANDLE(STATUS.load(Ordering::SeqCst) as *mut core::ffi::c_void);
    // SAFETY: the handle is the one the service control manager gave this service, and the
    // status lives through the call.
    let _ = unsafe { SetServiceStatus(handle, &raw const status) };
}

const fn state_of(phase: Phase) -> SERVICE_STATUS_CURRENT_STATE {
    match phase {
        Phase::StartPending => SERVICE_START_PENDING,
        Phase::Running => SERVICE_RUNNING,
        Phase::StopPending => SERVICE_STOP_PENDING,
        Phase::Stopped => SERVICE_STOPPED,
    }
}
