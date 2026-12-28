// SPDX-License-Identifier: Apache-2.0
//! Linux and macOS: the group a process is created in, the request to be ended with its
//! parent, and the signals (spec F10, D-F10-11 and D-F10-20).
//!
//! **What is contained, exactly.**
//!
//! - *Linux:* the child becomes the leader of a session and group of its own and asks the
//!   kernel, before its program runs, to be sent the kill signal when its parent ends. The
//!   request covers the child itself; what the child started is reached by a signal to the
//!   group, which Fire sends on every end it can observe. A program that leaves its group on
//!   purpose is outside this.
//! - *macOS:* a group of its own. The system has no signal for a parent's end, so a child
//!   survives a hard kill of Fire until the next `fire` command ends it (D-F10-21).
//!
//! **The group is signalled only while its leader has not been collected.** A process id is
//! the system's to give out again once its process has been waited for. So the launcher looks
//! whether the child has ended *without* collecting it ([`has_ended`]), signals the group, and
//! collects last: until then the id is the child's, and the group is the one created here.
#![allow(unsafe_code)]

use std::io;
use std::os::unix::process::CommandExt;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fire_types::service::{ProcessStart, StartClock};

use super::{CounterNames, Counters, MachineTime, Recorded};

/// The signals Fire sends, as this system numbers them.
pub(crate) const TERM: i32 = libc::SIGTERM;
pub(crate) const INT: i32 = libc::SIGINT;
pub(crate) const KILL: i32 = libc::SIGKILL;

/// Makes what `command` starts contained from its first instruction: nothing of the program
/// runs before the group exists and, on Linux, before the request to end with its parent.
///
/// On Linux the request names the *thread* that starts the child: when that thread ends, the
/// child is ended, even if Fire lives on. A child must therefore be launched from a thread
/// that lives at least as long as the child is wanted.
pub(crate) fn contain<C: CommandExt>(command: &mut C) {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: the call takes no argument and cannot fail.
        let parent = unsafe { libc::getpid() };
        // SAFETY: the closure runs in the new process between the fork and the program. It
        // calls only functions that are safe there — three system calls and the reading of
        // the error number — and it allocates nothing and takes no lock. It captures one
        // number, by value.
        unsafe {
            command.pre_exec(move || {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) == -1 {
                    return Err(io::Error::last_os_error());
                }
                // A parent that ended between the fork and the request was not there to be
                // told of: the request would never fire. Noticed here, the child does not
                // start its program.
                if libc::getppid() != parent {
                    return Err(io::Error::from_raw_os_error(libc::ESRCH));
                }
                Ok(())
            });
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        // A group of its own, led by the child. The standard library asks for it as part of
        // the creation, so no code of the program runs outside it.
        command.process_group(0);
    }
}

/// Whether the child `leader` has ended — without collecting it, so that its id stays its
/// own. `leader` must be a child of this process that has not been waited for.
pub(crate) fn has_ended(leader: u32) -> io::Result<bool> {
    // SAFETY: the structure is plain data for which all-zero is a valid value.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a live place for the result. The flags ask about a child that has
    // exited, return at once when it has not, and leave it waitable.
    let result = unsafe {
        libc::waitid(
            libc::P_PID,
            libc::id_t::from(leader),
            &raw mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    // Zeroed before the call: the system writes the signal's number only when the child has
    // ended.
    Ok(info.si_signo != 0)
}

/// Sends `signal` to the group that `leader` leads. `leader` must be a child of this process
/// that was started by [`contain`] and has not been waited for.
pub(crate) fn signal_group(leader: u32, signal: i32) -> io::Result<()> {
    // A group is named by the negative of its leader's id. Nought would mean Fire's own group
    // and one would mean every process Fire may signal: neither can be a child's id, and
    // neither is ever passed on.
    let group = match i32::try_from(leader) {
        Ok(leader) if leader > 1 => -leader,
        _ => return Err(io::Error::from_raw_os_error(libc::ESRCH)),
    };
    // SAFETY: plain values; the call touches no memory of this process.
    if unsafe { libc::kill(group, signal) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The system's own creation time of the child `leader`, exactly as given. `None`: the
/// system did not say.
#[cfg(target_os = "linux")]
pub(crate) fn created(leader: u32) -> Option<ProcessStart> {
    // The process table's line for the child. Its second field is the program's name in
    // parentheses, which may itself hold spaces and parentheses; what follows the last
    // closing one is plain fields, and the creation time is the twentieth of them.
    let line = std::fs::read_to_string(format!("/proc/{leader}/stat")).ok()?;
    let after = &line[line.rfind(')')? + 1..];
    let ticks = after.split_ascii_whitespace().nth(19)?.parse().ok()?;
    Some(ProcessStart {
        ticks,
        clock: StartClock::LinuxBootTicks,
    })
}

/// The system's own creation time of the child `leader`, exactly as given. `None`: the
/// system did not say.
#[cfg(target_os = "macos")]
pub(crate) fn created(leader: u32) -> Option<ProcessStart> {
    let id = libc::c_int::try_from(leader).ok()?;
    // SAFETY: the structure is plain data for which all-zero is a valid value.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = libc::c_int::try_from(size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: `info` is a live place of the size passed, which is the size this flavour of
    // the call documents.
    let written =
        unsafe { libc::proc_pidinfo(id, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    if written != size {
        return None;
    }
    let ticks = info
        .pbi_start_tvsec
        .checked_mul(1_000_000)?
        .checked_add(info.pbi_start_tvusec)?;
    Some(ProcessStart {
        ticks,
        clock: StartClock::UnixMicros,
    })
}

/// The system's own creation time of the child `leader`. This system has no clock the record
/// knows, so nothing is said.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn created(_leader: u32) -> Option<ProcessStart> {
    None
}

// ── what a process holds, and what the machine is doing ──────────────────────

/// The counters the figures of a sample are read from on this system.
#[cfg(target_os = "linux")]
pub(crate) const COUNTER_NAMES: CounterNames = CounterNames {
    resident_bytes: "VmRSS",
    resident_peak_bytes: "VmHWM",
    private_bytes: "RssAnon",
    cpu_ms: "utime+stime",
};

/// The counters the figures of a sample are read from on this system. Only the resident
/// size is read here; the others are absent, and their names are never used.
#[cfg(not(target_os = "linux"))]
pub(crate) const COUNTER_NAMES: CounterNames = CounterNames {
    resident_bytes: "pti_resident_size",
    resident_peak_bytes: "",
    private_bytes: "",
    cpu_ms: "",
};

/// The plain fields of the process table's line for `id`: what follows the program's name,
/// which is in parentheses and may itself hold spaces and parentheses.
#[cfg(target_os = "linux")]
fn table_fields(id: u32) -> Option<Vec<String>> {
    let line = std::fs::read_to_string(format!("/proc/{id}/stat")).ok()?;
    let after = &line[line.rfind(')')? + 1..];
    Some(after.split_ascii_whitespace().map(str::to_owned).collect())
}

/// What the process `id` holds now. Of the process itself, not of what it started.
#[cfg(target_os = "linux")]
pub(crate) fn counters(id: u32) -> Counters {
    let mut counters = Counters::default();
    if let Ok(status) = std::fs::read_to_string(format!("/proc/{id}/status")) {
        // Each line is a name, a colon, a figure and its unit, which is always kibibytes.
        let kibibytes = |name: &str| {
            status
                .lines()
                .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
                .and_then(|rest| rest.split_ascii_whitespace().next()?.parse::<u64>().ok())
                .and_then(|figure| figure.checked_mul(1024))
        };
        counters.resident_bytes = kibibytes(COUNTER_NAMES.resident_bytes);
        counters.resident_peak_bytes = kibibytes(COUNTER_NAMES.resident_peak_bytes);
        counters.private_bytes = kibibytes(COUNTER_NAMES.private_bytes);
    }
    // SAFETY: the call takes one plain value and touches no memory of this process.
    let per_second = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).unwrap_or(0);
    if let Some(fields) = table_fields(id)
        && per_second > 0
    {
        // The twelfth and thirteenth plain fields: time in user mode and in the kernel, in
        // clock ticks.
        let spent = |at: usize| fields.get(at)?.parse::<u64>().ok();
        counters.cpu_ms = spent(11)
            .zip(spent(12))
            .and_then(|(user, kernel)| (user + kernel).checked_mul(1000))
            .map(|milliticks| milliticks / per_second);
    }
    counters
}

/// What the process `id` holds now: its resident size. The system's other counters are in
/// units that differ between machines and are not read here, so they are absent.
#[cfg(target_os = "macos")]
pub(crate) fn counters(id: u32) -> Counters {
    let mut counters = Counters::default();
    let Ok(id) = libc::c_int::try_from(id) else {
        return counters;
    };
    // SAFETY: the structure is plain data for which all-zero is a valid value.
    let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
    let Ok(size) = libc::c_int::try_from(size_of::<libc::proc_taskinfo>()) else {
        return counters;
    };
    // SAFETY: `info` is a live place of the size passed, which is the size this flavour of
    // the call documents.
    let written =
        unsafe { libc::proc_pidinfo(id, libc::PROC_PIDTASKINFO, 0, (&raw mut info).cast(), size) };
    if written == size {
        counters.resident_bytes = Some(info.pti_resident_size);
    }
    counters
}

/// A system with no reader: nothing is known.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn counters(_id: u32) -> Counters {
    Counters::default()
}

/// The machine's processor time so far. `None`: the system did not say.
#[cfg(target_os = "linux")]
pub(crate) fn machine_time() -> Option<MachineTime> {
    // The first line of the kernel's table: the word `cpu` and, in clock ticks, the time
    // spent in user mode, at low priority, in the kernel, idle, waiting for a device, and in
    // three kinds of interrupt and theft. What follows those eight is already counted in them.
    let table = std::fs::read_to_string("/proc/stat").ok()?;
    let mut fields = table.lines().next()?.split_ascii_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let times: Vec<u64> = fields
        .take(8)
        .map_while(|field| field.parse().ok())
        .collect();
    if times.len() < 5 {
        return None;
    }
    Some(MachineTime {
        idle: times[3] + times[4],
        total: times.iter().sum(),
    })
}

/// The machine's processor time so far. This system's counter is not read here, so nothing
/// is said, and a sample has no percentages.
#[cfg(not(target_os = "linux"))]
pub(crate) fn machine_time() -> Option<MachineTime> {
    None
}

// ── a process named by a record ──────────────────────────────────────────────

/// Whether a process with `id` is running: there, and not merely waiting to be collected.
#[cfg(target_os = "linux")]
fn running(id: u32) -> bool {
    // The first plain field is the state; `Z` and `X` are a process that has ended.
    table_fields(id)
        .and_then(|fields| fields.first().cloned())
        .is_some_and(|state| state != "Z" && state != "X")
}

/// Whether a process with `id` is there.
#[cfg(not(target_os = "linux"))]
fn running(id: u32) -> bool {
    let Ok(id) = libc::pid_t::try_from(id) else {
        return false;
    };
    // SAFETY: plain values. Signal nought is sent to nothing: the call only says whether the
    // process could be signalled. An id of nought or less is never passed.
    id > 0 && unsafe { libc::kill(id, 0) } == 0
}

/// The full path of the program the process `id` runs. `None`: the system did not say.
#[cfg(target_os = "linux")]
fn program_of(id: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{id}/exe")).ok()
}

/// The full path of the program the process `id` runs. `None`: the system did not say.
#[cfg(target_os = "macos")]
fn program_of(id: u32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;

    let id = libc::c_int::try_from(id).ok()?;
    let mut path = vec![0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let size = u32::try_from(path.len()).ok()?;
    // SAFETY: `path` is writable for `size` bytes, which is the size the call documents.
    let written = unsafe { libc::proc_pidpath(id, path.as_mut_ptr().cast(), size) };
    let written = usize::try_from(written)
        .ok()
        .filter(|written| *written > 0)?;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(
        path.get(..written)?,
    )))
}

/// A system with no reader: nothing is known.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn program_of(_id: u32) -> Option<PathBuf> {
    None
}

/// Ends the process a record names — **only if it is the process Fire started** (spec F10,
/// D-F10-21): a process with that id is running, **and** its creation time is the recorded
/// one, **and** its program is the recorded file. On any other finding nothing is touched.
///
/// **This is the one place a process id comes from outside**, and the one place a group is
/// signalled that this process did not create. A process that passes the three checks was
/// started by the launcher, so it leads a group of its own, and the signal goes to that group.
/// The checks and the signal are separate calls, and these systems offer nothing that makes
/// them one: a process would have to end, and its id be given to another process that then
/// became the leader of a group, between two adjacent calls.
pub(crate) fn end_if_started_here(
    id: u32,
    started: ProcessStart,
    program: &Path,
    wait: Duration,
) -> Recorded {
    if !running(id) {
        return Recorded::NoProcess;
    }
    match created(id) {
        Some(found) if found == started => {}
        Some(_) => return Recorded::AnotherCreationTime,
        None => return Recorded::Unreadable,
    }
    match program_of(id) {
        Some(path) if super::same_file(&path, program) => {}
        Some(_) => return Recorded::AnotherProgram,
        None => return Recorded::Unreadable,
    }
    if signal_group(id, KILL).is_err() {
        return Recorded::NotGone;
    }
    let deadline = Instant::now() + wait;
    while running(id) {
        if Instant::now() >= deadline {
            return Recorded::NotGone;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Recorded::Ended
}

/// What a record of the running process `id` would hold. For the tests of the reconciliation.
#[cfg(test)]
pub(crate) fn identity(id: u32) -> Option<(ProcessStart, PathBuf)> {
    Some((created(id)?, program_of(id)?))
}

/// The processor time this program has used so far, in milliseconds: its own counters, read
/// as any process's are. `None`: the system did not say.
pub(crate) fn own_cpu_ms() -> Option<u64> {
    counters(std::process::id()).cpu_ms
}

// ── the engines' account (spec F19, D-F19-61, D-F19-62) ─────────────────────

/// The user and group ids of the account `name`, from the system's user database. `None`: there
/// is no such account.
pub(crate) fn user(name: &str) -> io::Result<Option<(u32, u32)>> {
    let name =
        std::ffi::CString::new(name).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut size = 1024_usize;
    loop {
        let mut buffer = vec![0_u8; size];
        // SAFETY: the structure is plain data for which all-zero is a valid value.
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: `name` is a C string that lives across the call; `entry` and `buffer` are live
        // places of the sizes passed, which the call fills and points `found` into; nothing is
        // kept after it returns but the two numbers read below, while `buffer` still lives.
        let error = unsafe {
            libc::getpwnam_r(
                name.as_ptr(),
                &raw mut entry,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &raw mut found,
            )
        };
        if error == libc::ERANGE && size < 1 << 20 {
            size *= 4;
            continue;
        }
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error));
        }
        if found.is_null() {
            return Ok(None);
        }
        return Ok(Some((entry.pw_uid, entry.pw_gid)));
    }
}

/// What the account `name` is beyond its name (spec F19, D-F19-73): its user id, its shell and
/// the names of every group it is in, from the user database. `None`: there is no such account.
pub(crate) fn standing(name: &str) -> io::Result<Option<crate::account::Standing>> {
    let name =
        std::ffi::CString::new(name).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut size = 1024_usize;
    let (uid, gid, shell) = loop {
        let mut buffer = vec![0_u8; size];
        // SAFETY: the structure is plain data for which all-zero is a valid value.
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: as in `user`: `name` lives across the call, `entry` and `buffer` are live places
        // of the sizes passed; the shell is copied out below while `buffer` still lives.
        let error = unsafe {
            libc::getpwnam_r(
                name.as_ptr(),
                &raw mut entry,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &raw mut found,
            )
        };
        if error == libc::ERANGE && size < 1 << 20 {
            size *= 4;
            continue;
        }
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error));
        }
        if found.is_null() {
            return Ok(None);
        }
        let shell = if entry.pw_shell.is_null() {
            String::new()
        } else {
            // SAFETY: the call pointed the shell at a C string inside `buffer`, which lives.
            unsafe { std::ffi::CStr::from_ptr(entry.pw_shell) }
                .to_string_lossy()
                .into_owned()
        };
        break (entry.pw_uid, entry.pw_gid, shell);
    };
    let mut groups = Vec::new();
    for id in group_ids(&name, gid)? {
        groups.extend(group_name(id)?);
    }
    Ok(Some(crate::account::Standing {
        uid,
        groups,
        shell: Some(shell),
        administrator: false,
    }))
}

/// Every group id the account `name`, whose own group is `gid`, is in.
fn group_ids(name: &std::ffi::CStr, gid: u32) -> io::Result<Vec<u32>> {
    let mut count: libc::c_int = 64;
    loop {
        let room = usize::try_from(count).unwrap_or(0);
        #[cfg(target_vendor = "apple")]
        let ids = {
            let mut ids: Vec<libc::c_int> = vec![0; room];
            let base = libc::c_int::try_from(gid).unwrap_or(-1);
            // SAFETY: `name` is a C string; `ids` holds `count` places, as `count` says.
            let got = unsafe {
                libc::getgrouplist(name.as_ptr(), base, ids.as_mut_ptr(), &raw mut count)
            };
            (
                got,
                ids.into_iter()
                    .map(libc::c_int::cast_unsigned)
                    .collect::<Vec<u32>>(),
            )
        };
        #[cfg(not(target_vendor = "apple"))]
        let ids = {
            let mut ids: Vec<libc::gid_t> = vec![0; room];
            // SAFETY: `name` is a C string; `ids` holds `count` places, as `count` says.
            let got =
                unsafe { libc::getgrouplist(name.as_ptr(), gid, ids.as_mut_ptr(), &raw mut count) };
            (got, ids)
        };
        let (got, mut ids) = ids;
        if got >= 0 {
            ids.truncate(usize::try_from(count).unwrap_or(0));
            return Ok(ids);
        }
        // Too few places: the call said how many it needs, or the room is doubled.
        let wanted = usize::try_from(count).unwrap_or(0);
        if wanted <= room {
            count = libc::c_int::try_from(room * 2).unwrap_or(libc::c_int::MAX);
        }
        if room >= 1 << 16 {
            return Err(io::Error::other(
                "the account is in too many groups to read",
            ));
        }
    }
}

/// The name of the group `gid`. `None`: the database has no group of that id.
fn group_name(gid: u32) -> io::Result<Option<String>> {
    let mut size = 1024_usize;
    loop {
        let mut buffer = vec![0_u8; size];
        // SAFETY: the structure is plain data for which all-zero is a valid value.
        let mut entry: libc::group = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::group = std::ptr::null_mut();
        // SAFETY: `entry` and `buffer` are live places of the sizes passed, which the call fills
        // and points `found` into; the name is copied out below while `buffer` still lives.
        let error = unsafe {
            libc::getgrgid_r(
                gid,
                &raw mut entry,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &raw mut found,
            )
        };
        if error == libc::ERANGE && size < 1 << 20 {
            size *= 4;
            continue;
        }
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error));
        }
        if found.is_null() || entry.gr_name.is_null() {
            return Ok(None);
        }
        // SAFETY: the call pointed the name at a C string inside `buffer`, which lives.
        let name = unsafe { std::ffi::CStr::from_ptr(entry.gr_name) };
        return Ok(Some(name.to_string_lossy().into_owned()));
    }
}

/// Every group id the account `name`, whose own group is `gid`, is in, from the user database
/// (spec F19, D-F19-74). Linux: a card's device files belong to a group there alone.
#[cfg(target_os = "linux")]
pub(crate) fn groups_of(name: &str, gid: u32) -> io::Result<Vec<u32>> {
    let name =
        std::ffi::CString::new(name).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    group_ids(&name, gid)
}

/// The id of the group `name`, from the group database. `None`: the machine has no such group.
/// Linux, as [`groups_of`].
#[cfg(target_os = "linux")]
pub(crate) fn group_id(name: &str) -> io::Result<Option<u32>> {
    let name =
        std::ffi::CString::new(name).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut size = 1024_usize;
    loop {
        let mut buffer = vec![0_u8; size];
        // SAFETY: the structure is plain data for which all-zero is a valid value.
        let mut entry: libc::group = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::group = std::ptr::null_mut();
        // SAFETY: `name` is a C string that lives across the call; `entry` and `buffer` are live
        // places of the sizes passed, which the call fills and points `found` into; only the
        // number is read afterwards.
        let error = unsafe {
            libc::getgrnam_r(
                name.as_ptr(),
                &raw mut entry,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &raw mut found,
            )
        };
        if error == libc::ERANGE && size < 1 << 20 {
            size *= 4;
            continue;
        }
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error));
        }
        return Ok((!found.is_null()).then_some(entry.gr_gid));
    }
}

/// Makes what `command` starts run as `account` (spec F10, D-F10-113; spec F19, D-F19-62,
/// D-F19-74): in the child, its groups — the account's device groups and no other; none drops
/// every group — then its group, then its user. Called before [`contain`], so that the request
/// to end with the parent, which the kernel clears when the user changes, is made after.
///
/// The standard library's own change of user is not used: it drops every group.
///
/// A system that refuses to set the groups refuses the start — unless the start changes nothing
/// of who the child is ([`RunAs::changes_nothing_for`](crate::account::RunAs::changes_nothing_for)),
/// which is decided here, before the fork.
pub(crate) fn run_as<C: CommandExt>(command: &mut C, account: crate::account::RunAs) {
    let groups: Vec<libc::gid_t> = account.groups.iter().flatten().copied().collect();
    #[cfg(target_os = "linux")]
    let count: libc::size_t = groups.len();
    #[cfg(not(target_os = "linux"))]
    let count = libc::c_int::try_from(groups.len()).unwrap_or(0);
    let (uid, gid) = (account.uid, account.gid);
    // SAFETY: the four calls take no argument and cannot fail.
    let (user, group) = unsafe {
        (
            (libc::getuid(), libc::geteuid()),
            (libc::getgid(), libc::getegid()),
        )
    };
    let unchanged = account.changes_nothing_for(user, group);
    // SAFETY: the closure runs in the new process between the fork and the program. It calls
    // only functions that are safe there — three system calls and the reading of the error
    // number — allocates nothing and takes no lock. The list and the flag it reads were made
    // before the fork.
    unsafe {
        command.pre_exec(move || {
            if libc::setgroups(count, groups.as_ptr()) == -1 {
                let error = io::Error::last_os_error();
                // Let through only where nothing of the child's identity changes — a test that
                // starts a child as its own account, which keeps its parent's groups as it
                // would without the account. Where the user or the group changes, or there is
                // a group to give, it is a refusal: a kernel that refuses the groups and allows
                // the user (a user namespace that denies `setgroups`) would otherwise run the
                // child as the account's user in the groups of Fire's own account.
                if !(unchanged && error.raw_os_error() == Some(libc::EPERM)) {
                    return Err(error);
                }
            }
            if libc::setgid(gid) == -1 {
                return Err(io::Error::last_os_error());
            }
            if libc::setuid(uid) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// Sets this process's file-creation mask to `077`: what it makes from now on gives its group and
/// others nothing (spec F19, D-F19-62).
pub(crate) fn owner_only_files() {
    // SAFETY: a plain value; the call cannot fail and touches no memory of this process.
    unsafe {
        libc::umask(0o077);
    }
}

// ── being asked to end (D-F10-21) ────────────────────────────────────────────

/// The signal handler. It runs in the middle of whatever the program was doing, so it does
/// the one thing that is allowed there without a second thought: it stores to an atomic.
extern "C" fn on_signal(_signal: libc::c_int) {
    crate::interrupt::ASKED.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn watch_for_end() -> io::Result<()> {
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: `action` is zeroed, which is a valid value of the structure, and then
        // filled: an empty mask, the handler above — whose whole body is a store to an
        // atomic, which may be done in a signal handler — and the flag that resumes a system
        // call the signal interrupted. `sigaction` reads the structure and keeps no pointer
        // to it; the handler is a function that lives as long as the program.
        let installed = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&raw mut action.sa_mask);
            libc::sigaction(signal, &raw const action, std::ptr::null_mut())
        };
        if installed == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub(crate) fn ask_to_end(id: u32) -> io::Result<()> {
    let id = libc::pid_t::try_from(id).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
    // SAFETY: no pointer is passed. The caller holds the handle of this child and has not
    // waited for it, so the id is still that child's and no other process's.
    if unsafe { libc::kill(id, libc::SIGTERM) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The effective user this process runs as (spec F10, D-F10-130).
pub(crate) fn effective_uid() -> u32 {
    // SAFETY: the call takes no argument and cannot fail.
    unsafe { libc::geteuid() }
}
