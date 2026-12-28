// SPDX-License-Identifier: Apache-2.0
//! The only module of the crate that calls a Unix system directly (spec F02, D-F02-29).
//!
//! Three calls, none of which the standard library has a form of: the free space of a volume,
//! taking the page cache out of the way of a read, and — on macOS — one key of the system's
//! key-value interface, the installed memory, for the one reading of memory every start of an
//! engine is checked against (spec F10, `AR-F02-1`). Everything else Linux and macOS answer comes
//! from files, from the system's own command for that interface, or from the standard library.
#![allow(unsafe_code)]

use std::ffi::CString;
use std::path::Path;

/// Widens a `statvfs` field to 64 bits.
///
/// Those fields are 64-bit on Linux and 32-bit on macOS. A cast is lossless on one and flagged on
/// the other, and `u64::from` is the reverse, so this conversion is correct for both and compiles
/// to nothing where the width already matches.
fn widen<T: TryInto<u64>>(value: T) -> u64 {
    value.try_into().unwrap_or(0)
}

/// The size and the free space of the volume that holds `path`, in bytes.
pub fn volume_space(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt as _;
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: the structure is a plain record of numbers, so all-zero is a valid value for it,
    // and it is filled by the call below before anything reads it.
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: the path is a valid, NUL-terminated string that outlives the call, and the output
    // is a local this frame owns.
    let answered = unsafe { libc::statvfs(path.as_ptr(), std::ptr::addr_of_mut!(stats)) } == 0;
    if !answered {
        return None;
    }
    let block = if stats.f_frsize > 0 {
        widen(stats.f_frsize)
    } else {
        widen(stats.f_bsize)
    };
    Some((
        block.saturating_mul(widen(stats.f_blocks)),
        block.saturating_mul(widen(stats.f_bavail)),
    ))
}

/// Asks macOS to keep what this file reads out of the page cache, so that a read measures the
/// volume and not memory.
#[cfg(target_os = "macos")]
pub fn no_cache(file: &std::fs::File) -> bool {
    use std::os::unix::io::AsRawFd as _;
    /// Turn the cache off for this descriptor.
    const F_NOCACHE: libc::c_int = 48;
    // SAFETY: the descriptor belongs to a file this process holds open for the whole call.
    unsafe { libc::fcntl(file.as_raw_fd(), F_NOCACHE, 1) != -1 }
}

/// The key of the system's key-value interface that holds the installed memory, in bytes.
/// The probe's macOS reader asks the system's own command for the same key, so the two
/// figures are one figure.
#[cfg(target_os = "macos")]
pub const INSTALLED_MEMORY_KEY: &std::ffi::CStr = c"hw.memsize";

/// The memory installed in the machine, in bytes, from the system's key-value interface.
/// `None`: the system did not answer, or answered something that is not a 64-bit count.
///
/// This is the call in the system's base library, which every program links: it needs no
/// framework, so it can be cross-built without a vendor kit (spec F17, D-F17-4).
#[cfg(target_os = "macos")]
pub fn installed_memory() -> Option<u64> {
    let mut bytes: u64 = 0;
    let mut size = std::mem::size_of::<u64>();
    // SAFETY: the name is a NUL-terminated constant. `bytes` is a live 64-bit number and
    // `size` holds its size, which is what the system writes for this key and how much it may
    // write. No new value is set: the pointer for one is null and its length nought.
    let answered = unsafe {
        libc::sysctlbyname(
            INSTALLED_MEMORY_KEY.as_ptr(),
            std::ptr::addr_of_mut!(bytes).cast(),
            std::ptr::addr_of_mut!(size),
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    (answered && size == std::mem::size_of::<u64>() && bytes > 0).then_some(bytes)
}

/// The raw bytes a key of the system's key-value interface holds, read directly through
/// `sysctlbyname` in the system's base library (spec F02, D-F02-49). `None`: the key does not
/// exist here, or the system refused.
#[cfg(target_os = "macos")]
pub fn sysctl_bytes(name: &str) -> Option<Vec<u8>> {
    let name = CString::new(name).ok()?;
    let mut size: usize = 0;
    // SAFETY: a null output with a zero length asks for the size, as the call is documented; the
    // name is NUL-terminated and nothing new is set.
    let asked = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::addr_of_mut!(size),
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    if !asked || size == 0 {
        return None;
    }
    let mut bytes = vec![0u8; size];
    // SAFETY: `bytes` holds `size` writable bytes, which is what the call is told it may write;
    // it writes back how many it did.
    let read = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            bytes.as_mut_ptr().cast(),
            std::ptr::addr_of_mut!(size),
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    if !read {
        return None;
    }
    bytes.truncate(size);
    Some(bytes)
}

/// The first fields of the kernel's 64-bit virtual-memory statistics, through the speculative
/// count: the revision every macOS answers (`HOST_VM_INFO64_REV0`). Declared here rather than taken
/// from the C library's binding, whose structure carries the fields of the newest system and so
/// asks an older kernel for more than it has.
#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Default)]
struct VmStatisticsHead {
    free_count: u32,
    active_count: u32,
    inactive_count: u32,
    wire_count: u32,
    counters: [u64; 9],
    purgeable_count: u32,
    speculative_count: u32,
}

/// The pages the kernel counts as free (with the speculative pages it includes) and inactive.
#[cfg(target_os = "macos")]
pub fn free_and_inactive_pages() -> Option<(u64, u64)> {
    let mut statistics = VmStatisticsHead::default();
    let mut count = libc::mach_msg_type_number_t::try_from(
        std::mem::size_of::<VmStatisticsHead>() / std::mem::size_of::<libc::integer_t>(),
    )
    .ok()?;
    // SAFETY: the host port of this task is always valid to ask; the output is a local of
    // exactly `count` 32-bit units, which is what the call is told it may write.
    #[allow(
        deprecated,
        reason = "the C library's binding marks the call, not the kernel"
    )]
    let status = unsafe {
        libc::host_statistics64(
            libc::mach_host_self(),
            libc::HOST_VM_INFO64,
            std::ptr::addr_of_mut!(statistics).cast(),
            std::ptr::addr_of_mut!(count),
        )
    };
    (status == libc::KERN_SUCCESS).then(|| {
        (
            u64::from(statistics.free_count),
            u64::from(statistics.inactive_count),
        )
    })
}

/// The version of the GNU C library this process runs on (`2.39`), asked of the library itself.
///
/// Fire's Linux builds are linked against the system's glibc (spec F17, D-F17-1), so the library
/// that answers is the system's own (spec F02, D-F02-43).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn glibc_version() -> Option<String> {
    // SAFETY: the call takes nothing and returns a pointer to a static, NUL-terminated string
    // owned by the library, which is never freed.
    let text = unsafe { libc::gnu_get_libc_version() };
    if text.is_null() {
        return None;
    }
    // SAFETY: checked non-null above; the string is static and NUL-terminated (see above).
    let text = unsafe { std::ffi::CStr::from_ptr(text) };
    crate::text::non_empty(&text.to_string_lossy())
}

/// Whether this account may open `path` for reading and writing, asked of the system without
/// opening it (spec F02, D-F02-76): `access(2)`, which checks the permission and nothing else.
/// Fire never runs with an identity other than the account's, so the real and the effective ids
/// are the same and the check is the one an open would meet.
pub fn may_read_and_write(path: &Path) -> Result<(), std::io::ErrorKind> {
    use std::os::unix::ffi::OsStrExt as _;
    let path =
        CString::new(path.as_os_str().as_bytes()).map_err(|_| std::io::ErrorKind::InvalidInput)?;
    // SAFETY: the path is a valid, NUL-terminated string that outlives the call; the call reads
    // it and writes nothing.
    let answer = unsafe { libc::access(path.as_ptr(), libc::R_OK | libc::W_OK) };
    if answer == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().kind())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_is_asked_without_opening() {
        // A file this process made may be read and written; one that is not there is not found.
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("probe");
        std::fs::write(&file, b"").unwrap();
        assert_eq!(may_read_and_write(&file), Ok(()));
        assert_eq!(
            may_read_and_write(&folder.path().join("absent")),
            Err(std::io::ErrorKind::NotFound)
        );
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn this_machine_states_its_c_library_version() {
        let version = glibc_version().expect("a glibc build runs on glibc");
        assert!(version.starts_with("2."), "{version}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn this_machine_states_its_installed_memory() {
        // At least a gibibyte, and a whole number of mebibytes: a count of memory, not noise.
        let bytes = installed_memory().expect("the system answers");
        assert!(bytes >= 1 << 30);
        assert_eq!(bytes % (1 << 20), 0);
    }

    #[test]
    fn a_volume_reports_a_size_and_free_space() {
        let (total, free) = volume_space(Path::new("/")).expect("the root volume answers");
        assert!(total > 0);
        assert!(free <= total);
    }

    #[test]
    fn a_path_that_does_not_exist_answers_nothing() {
        assert_eq!(volume_space(Path::new("/no/such/path/at/all")), None);
    }
}
