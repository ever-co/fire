// SPDX-License-Identifier: Apache-2.0
//! Linux: the kernel's Landlock rules (spec F10, D-F10-66).
//!
//! The rule set is made in Fire, before the process exists: the kernel's version is read, the
//! rule set is created for what [`crate::confine::landlock_plan`] says, and its rules are
//! added. In the child, between its creation and its program, two system calls set it: no new
//! privileges, and `landlock_restrict_self`. Neither allocates or takes a lock, so both may
//! be made there. Once set, the rules cannot be widened by the program, and everything it
//! starts inherits them.
//!
//! The kernel's interface is `include/uapi/linux/landlock.h`; its three calls have numbers in
//! the C library's bindings and no wrapper, so they are made through `syscall`.
#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;

use crate::confine::LandlockPlan;

/// Asks `landlock_create_ruleset` for the version instead of a rule set.
const CREATE_RULESET_VERSION: u32 = 1 << 0;
/// A rule naming a folder or a file, and the rights allowed beneath it.
const RULE_PATH_BENEATH: libc::c_int = 1;
/// A rule naming a TCP port, and the rights allowed on it.
const RULE_NET_PORT: libc::c_int = 2;

/// `struct landlock_ruleset_attr`, up to its network member. A kernel older than the network
/// rules has a shorter structure and accepts this one while the member is nought.
#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
    handled_access_net: u64,
}

/// `struct landlock_path_beneath_attr`, which the kernel declares packed.
#[repr(C, packed)]
struct PathBeneathAttr {
    allowed_access: u64,
    parent_fd: i32,
}

/// `struct landlock_net_port_attr`.
#[repr(C)]
struct NetPortAttr {
    allowed_access: u64,
    port: u64,
}

/// The kernel's Landlock version. Nought: it has none — older than 5.13, built without it,
/// or switched off at boot.
pub(crate) fn abi() -> u32 {
    // SAFETY: with the version flag the call reads no pointer (it must be null, with a size
    // of nought) and returns a number.
    let version = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<RulesetAttr>(),
            0_usize,
            CREATE_RULESET_VERSION,
        )
    };
    u32::try_from(version).unwrap_or(0)
}

/// A rule set made and filled, not yet set on any process. Its descriptor closes at the
/// program's start in the child (the kernel makes it close-on-exec), and here when this value
/// is dropped after the spawn.
#[derive(Debug)]
pub(crate) struct Ruleset(OwnedFd);

fn last() -> io::Error {
    io::Error::last_os_error()
}

/// Makes the rule set `plan` describes, with its rules for `folder`, `/dev/null` and the
/// port.
pub(crate) fn ruleset(plan: &LandlockPlan, folder: &Path) -> io::Result<Ruleset> {
    let attr = RulesetAttr {
        handled_access_fs: plan.handled_fs,
        handled_access_net: plan.handled_net,
    };
    // SAFETY: `attr` is a live structure of the size passed; the call reads it and keeps no
    // pointer to it.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const attr,
            size_of::<RulesetAttr>(),
            0_u32,
        )
    };
    let fd = RawFd::try_from(fd).map_err(|_| last())?;
    if fd < 0 {
        return Err(last());
    }
    // SAFETY: the call returned a new descriptor that nothing else owns.
    let ruleset = Ruleset(unsafe { OwnedFd::from_raw_fd(fd) });
    if let Some(rights) = plan.folder {
        beneath(&ruleset, folder, rights)?;
    }
    if let Some(rights) = plan.dev_null {
        beneath(&ruleset, Path::new(crate::confine::EMPTY_DEVICE), rights)?;
    }
    if plan.render_nodes {
        allow_render_nodes(&ruleset)?;
    }
    if let Some((port, rights)) = plan.port {
        let attr = NetPortAttr {
            allowed_access: rights,
            port: u64::from(port),
        };
        // SAFETY: `attr` is a live structure of the kind the rule type names; the call reads
        // it and keeps no pointer to it.
        let added = unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                ruleset.0.as_raw_fd(),
                RULE_NET_PORT,
                &raw const attr,
                0_u32,
            )
        };
        if added != 0 {
            return Err(last());
        }
    }
    Ok(ruleset)
}

/// Adds a rule allowing `rights` beneath `path`.
fn beneath(ruleset: &Ruleset, path: &Path, rights: u64) -> io::Result<()> {
    // Opened as a path only: nothing is read through it, and the rule names what it is.
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
        .open(path)?;
    allow_opened(ruleset, &opened, rights)
}

// A Vulkan driver opens a render node read/write. Grant WRITE_FILE on the checked
// descriptor only. Never grant writes on the directory or on display/control nodes.
// Missing or inaccessible nodes simply remain unavailable to the query.
fn allow_render_nodes(ruleset: &Ruleset) -> io::Result<()> {
    for minor in 128..=191 {
        let path = format!("/dev/dri/renderD{minor}");
        let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open(path)
        else {
            continue;
        };
        let metadata = file.metadata()?;
        if metadata.file_type().is_char_device()
            && libc::major(metadata.rdev()) == 226
            && libc::minor(metadata.rdev()) == minor
        {
            allow_opened(ruleset, &file, crate::confine::landlock::WRITE_FILE)?;
        }
    }
    Ok(())
}

fn allow_opened(ruleset: &Ruleset, opened: &File, rights: u64) -> io::Result<()> {
    let attr = PathBeneathAttr {
        allowed_access: rights,
        parent_fd: opened.as_raw_fd(),
    };
    // SAFETY: `attr` is a live structure of the kind the rule type names; the call reads it
    // and keeps no pointer to it. The descriptor in it is open until after the call.
    let added = unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            ruleset.0.as_raw_fd(),
            RULE_PATH_BENEATH,
            &raw const attr,
            0_u32,
        )
    };
    if added != 0 {
        return Err(last());
    }
    Ok(())
}

/// Sets `ruleset` in what `command` starts, between its creation and its program, after the
/// containment of `os::unix::contain`. A refusal there ends the child before its program runs:
/// the spawn fails, and nothing is started unconfined. The rule set's descriptor must stay open
/// until the spawn has returned.
pub(crate) fn restrict<C: CommandExt>(command: &mut C, ruleset: &Ruleset) {
    let fd = ruleset.0.as_raw_fd();
    let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: the closure runs in the new process between the fork and the program. It makes
    // two system calls and reads the error number; it allocates nothing and takes no lock. It
    // captures three numbers, by value; one names a descriptor the child inherited.
    unsafe {
        command.pre_exec(move || {
            // Without it the kernel refuses a rule set to a process that could gain privileges.
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, on, unused, unused, unused) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::syscall(libc::SYS_landlock_restrict_self, fd, 0_u32) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}
