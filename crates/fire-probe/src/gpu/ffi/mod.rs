// SPDX-License-Identifier: Apache-2.0
//! The only modules of the crate that call a vendor's library opened at run time (spec F02,
//! D-F02-38, amending D-F02-29).
//!
//! Every library here is opened **by name, at run time** and never linked, so the six builds keep
//! cross-building from Linux with no vendor kit (spec F17, D-F17-4). Each submodule turns what its
//! library says into a plain reading — owned strings and numbers, no handle and no pointer — and
//! decides nothing: the merge of a reading into the document lives in safe code beside it
//! (`gpu::vulkan`, …) and is tested with recorded readings on every platform.
//!
//! Three rules hold for every library:
//!
//! - **Opened from where a user cannot plant a file.** On Windows from the system folder only,
//!   never from the program's own folder or the search path. On Linux by the library's versioned
//!   name through the dynamic loader's own search, or from one fixed vendor folder. On macOS by
//!   absolute system path.
//! - **Never unloaded.** A graphics driver can leave threads of its own running, and unloading the
//!   code under them is how a probe would crash the program it describes.
//! - **Every structure has the layout of the vendor's header**, asserted by a unit test of its size
//!   and of the offset of every field the probe reads, for a 64-bit target.
#![allow(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

#[cfg(any(target_os = "windows", target_os = "linux"))]
pub mod level_zero;
#[cfg(target_os = "macos")]
pub mod metal;
#[cfg(target_os = "linux")]
pub mod rocm_smi;
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub mod vulkan;

/// Why a library could not be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// No file of that name where the probe looks.
    Absent,
    /// The file is there and does not export a function the probe needs.
    MissingFunction,
}

/// The libraries this process has opened, by the first name it was asked for. Kept for the
/// life of the process (see the module's rules).
fn opened() -> &'static Mutex<BTreeMap<&'static str, &'static libloading::Library>> {
    static OPENED: OnceLock<Mutex<BTreeMap<&'static str, &'static libloading::Library>>> =
        OnceLock::new();
    OPENED.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Opens the first of `names` that exists, from the places the module's rules allow.
pub fn open(names: &[&'static str]) -> Result<&'static libloading::Library, Unavailable> {
    let key = *names.first().ok_or(Unavailable::Absent)?;
    if let Ok(cache) = opened().lock()
        && let Some(library) = cache.get(key)
    {
        return Ok(library);
    }
    for name in names {
        let Some(library) = open_one(name) else {
            continue;
        };
        let library: &'static libloading::Library = Box::leak(Box::new(library));
        if let Ok(mut cache) = opened().lock() {
            cache.insert(key, library);
        }
        return Ok(library);
    }
    Err(Unavailable::Absent)
}

#[cfg(windows)]
fn open_one(name: &str) -> Option<libloading::Library> {
    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
    // SAFETY: the file is a vendor's library installed in the system folder, the only folder the
    // flag lets the loader look in; its initialisation routine is the vendor's and runs as it
    // does for every program on the machine that uses the library.
    unsafe { Library::load_with_flags(name, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .ok()
        .map(libloading::Library::from)
}

#[cfg(not(windows))]
fn open_one(name: &str) -> Option<libloading::Library> {
    // SAFETY: the name is a vendor library's versioned name, found through the dynamic loader's
    // own search or at an absolute system path; its initialisation routine is the vendor's and
    // runs as it does for every program on the machine that uses the library.
    unsafe { libloading::Library::new(name) }.ok()
}

/// Looks up one function of a library and copies the pointer out.
///
/// `T` must be the function's exact type, which each caller states beside the vendor header's
/// prototype it was written from.
pub fn function<T: Copy>(
    library: &'static libloading::Library,
    name: &[u8],
) -> Result<T, Unavailable> {
    // SAFETY: the caller names the function's exact type (see above); the library is never
    // unloaded, so the pointer stays valid for the life of the process.
    unsafe { library.get::<T>(name) }
        .map(|symbol| *symbol)
        .map_err(|_| Unavailable::MissingFunction)
}

/// A NUL-terminated string a library wrote into a fixed-size field, as owned text. `None` when it
/// is empty.
pub fn fixed_text(bytes: &[std::ffi::c_char]) -> Option<String> {
    let bytes: Vec<u8> = bytes
        .iter()
        .take_while(|byte| **byte != 0)
        // A `c_char` is a byte on every target; the cast only drops the sign.
        .map(|byte| byte.to_ne_bytes()[0])
        .collect();
    crate::text::non_empty(&String::from_utf8_lossy(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_that_is_not_there_is_absent_and_not_an_error() {
        assert_eq!(
            open(&[
                "fire-probe-no-such-library-1",
                "fire-probe-no-such-library-2"
            ])
            .err(),
            Some(Unavailable::Absent)
        );
        assert_eq!(open(&[]).err(), Some(Unavailable::Absent));
    }

    #[test]
    fn a_fixed_field_stops_at_its_terminator() {
        let mut field = [0 as std::ffi::c_char; 8];
        for (slot, byte) in field.iter_mut().zip(b"abc") {
            *slot = std::ffi::c_char::from_ne_bytes([*byte]);
        }
        assert_eq!(fixed_text(&field).as_deref(), Some("abc"));
        assert_eq!(fixed_text(&[0; 4]), None);
    }
}
