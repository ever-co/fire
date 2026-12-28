// SPDX-License-Identifier: Apache-2.0
//! Where Windows looks for the libraries of `fire-helper.exe`: in the system folder, and nowhere
//! else (spec F17, D-F17-87). The folder a program lies in is otherwise the first place.
//!
//! A module of the program alone: nothing else that links this crate gets the entry.
#![allow(unsafe_code)]

use windows::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
};

/// The program's load configuration, as far as it states anything. Windows reads it before it
/// loads the first library the program names. What is not named here is zero: not stated.
#[repr(C, align(8))]
struct LoadConfiguration {
    /// How many bytes of the structure there are.
    size: u32,
    not_stated: [u8; 74],
    /// Where the libraries the program names are looked for.
    dependent_load_flags: u16,
    not_stated_either: [u64; 9],
}

// The place Windows' own header gives the member.
const _: () = assert!(std::mem::offset_of!(LoadConfiguration, dependent_load_flags) == 78);

// SAFETY: both linkers Fire is built with take the symbol of this name as the program's load
// configuration. The C runtime's own is linked only where no object defines one, and the value
// has the layout of Windows' header, which the assertion above holds.
#[used]
#[unsafe(export_name = "_load_config_used")]
static LOAD_CONFIGURATION: LoadConfiguration = LoadConfiguration {
    #[allow(clippy::cast_possible_truncation)]
    size: size_of::<LoadConfiguration>() as u32,
    not_stated: [0; 74],
    #[allow(clippy::cast_possible_truncation)]
    dependent_load_flags: LOAD_LIBRARY_SEARCH_SYSTEM32.0 as u16,
    not_stated_either: [0; 9],
};

/// The same for the libraries that are opened while the program runs. Called first in `main`.
/// Every Windows that Fire runs on has the call, and one that refused it would only leave the
/// order as it was.
pub(crate) fn from_the_system_folder_only() {
    // SAFETY: a plain value; the call touches no memory of this process.
    let _ = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}
