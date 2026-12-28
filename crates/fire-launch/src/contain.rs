// SPDX-License-Identifier: Apache-2.0
//! What the per-user launcher started ends with it (spec F17, D-F17-83).
//!
//! The task scheduler ends a task by ending the program the task started, and nothing that
//! program started: ended that way alone, the launcher would leave `fire.exe` serving. So before
//! it starts `fire.exe` the launcher joins a job object of its own, one that ends its members
//! when its last handle closes. The launcher holds the only handle and never closes it; the
//! system does when the launcher ends — by itself, or ended by the task scheduler, a sign-out or
//! a person — and ends `fire.exe` and everything `fire.exe` started with it. A program started
//! in a process of a job is in that job, so nothing has to be done to `fire.exe` itself.
//!
//! The second module of this crate that allows unsafe code: a job object is reached through
//! the system's C functions.

#![allow(unsafe_code)]

use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::PCWSTR;

/// Puts this process in a job object that ends its members when this process ends. An error
/// is the system's refusal: the launcher then starts `fire.exe` as it is, because a server that
/// runs is worth more than none, and a stop asks it to end before it ends the task (D-F17-83).
pub(crate) fn end_with_this_process() -> windows::core::Result<()> {
    // SAFETY: no security attributes and no name are valid arguments: the job is anonymous, so
    // no other process can open it, and its handle is not inheritable.
    let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // Only this flag: without the break-away flags a member that asks to leave is refused.
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // The size of a structure of a few hundred bytes fits the system's 32-bit length.
    #[allow(clippy::cast_possible_truncation)]
    let length = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
    // SAFETY: `job` is the handle the call above gave; `limits` is a live value of exactly the
    // type this information class documents, and `length` is its size.
    unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            length,
        )
    }?;
    // SAFETY: `job` is a valid job handle, and the pseudo-handle of this process is always
    // valid. The job's handle is never closed by this program: it stays open for as long as the
    // process lives, and the system closes it — and ends the members — when the process ends.
    unsafe { AssignProcessToJobObject(job, GetCurrentProcess()) }
}
