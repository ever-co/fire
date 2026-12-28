// SPDX-License-Identifier: Apache-2.0
//! ROCm's management library (spec F02, D-F02-40). Linux.
//!
//! Initialised, asked how many cards it monitors and each one's bus id, and shut down. That a card
//! is listed is the fact: the user space of AMD's compute stack is installed and sees it. Memory and
//! the target come from the kernel's own files, which this library reads too.
#![allow(
    clippy::doc_markdown,
    reason = "ROCm is the vendor's name for its stack, not code"
)]
#![allow(unsafe_code)]

use crate::gpu::amd::{SmiReading, smi_address};
use crate::gpu::ffi::{Unavailable, function, open};

/// The library's versioned names, newest first, then the vendor's own folder.
const LIBRARY: &[&str] = &[
    "librocm_smi64.so.7",
    "librocm_smi64.so.6",
    "librocm_smi64.so.5",
    "librocm_smi64.so.1",
    "/opt/rocm/lib/librocm_smi64.so.7",
    "/opt/rocm/lib/librocm_smi64.so.6",
    "/opt/rocm/lib/librocm_smi64.so.5",
    "/opt/rocm/lib/librocm_smi64.so.1",
    "/opt/rocm/lib/librocm_smi64.so",
];

const SUCCESS: u32 = 0;
/// More cards than any machine carries; a larger count is cut here rather than trusted.
const MOST: u32 = 64;

// The prototypes, from `rocm_smi.h`.
type Init = unsafe extern "C" fn(u64) -> u32;
type NumDevices = unsafe extern "C" fn(*mut u32) -> u32;
type PciId = unsafe extern "C" fn(u32, *mut u64) -> u32;
type ShutDown = unsafe extern "C" fn() -> u32;

/// Asks the library for the cards it monitors. Never fails: an absent library is a fact.
pub fn read() -> SmiReading {
    let library = match open(LIBRARY) {
        Ok(library) => library,
        Err(Unavailable::Absent) => return SmiReading::Absent,
        Err(Unavailable::MissingFunction) => {
            return SmiReading::Failed("the library could not be opened".to_owned());
        }
    };
    let found = (|| {
        Some((
            function::<Init>(library, b"rsmi_init\0").ok()?,
            function::<NumDevices>(library, b"rsmi_num_monitor_devices\0").ok()?,
            function::<PciId>(library, b"rsmi_dev_pci_id_get\0").ok()?,
            function::<ShutDown>(library, b"rsmi_shut_down\0").ok()?,
        ))
    })();
    let Some((init, count_devices, pci_id, shut_down)) = found else {
        return SmiReading::Failed("the library lacks a function the probe calls".to_owned());
    };
    // SAFETY: no flags is the documented default initialisation.
    let status = unsafe { init(0) };
    if status != SUCCESS {
        return SmiReading::Failed(format!("initialising returned {status}"));
    }
    let mut count = 0u32;
    // SAFETY: the output is a local this frame owns.
    let counted = unsafe { count_devices(&raw mut count) } == SUCCESS;
    let mut addresses = Vec::new();
    if counted {
        for index in 0..count.min(MOST) {
            let mut bdfid = 0u64;
            // SAFETY: the index is below the count the library gave; the output is a local.
            if unsafe { pci_id(index, &raw mut bdfid) } == SUCCESS {
                addresses.push(smi_address(bdfid));
            }
        }
    }
    // SAFETY: initialised above and used no more after this call.
    unsafe { shut_down() };
    if counted {
        SmiReading::Listed(addresses)
    } else {
        SmiReading::Failed("counting the cards failed".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_this_machine_never_fails() {
        match read() {
            SmiReading::Absent | SmiReading::Failed(_) => {}
            SmiReading::Listed(addresses) => assert!(addresses.len() <= MOST as usize),
        }
    }
}
