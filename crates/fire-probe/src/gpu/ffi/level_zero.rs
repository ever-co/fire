// SPDX-License-Identifier: Apache-2.0
//! The Level Zero loader's calls (spec F02, D-F02-41). Windows and Linux.
//!
//! The loader is initialised for every device type, each driver's root devices are listed, and
//! each is asked for its properties and its memory properties. Nothing is created on a device.
//! Every structure below follows `ze_api.h`; the layout tests at the bottom hold each one to the
//! size and offsets that header gives for a 64-bit target.
#![allow(unsafe_code)]

use std::ffi::{c_char, c_void};

use crate::gpu::ffi::{Unavailable, fixed_text, function, open};
use crate::gpu::level_zero::{Device, DeviceType, Reading};

/// The loader's file, per platform.
#[cfg(windows)]
const LOADER: &[&str] = &["ze_loader.dll"];
#[cfg(not(windows))]
const LOADER: &[&str] = &["libze_loader.so.1"];

const SUCCESS: i32 = 0;
const STRUCTURE_TYPE_DEVICE_PROPERTIES: u32 = 0x3;
const STRUCTURE_TYPE_DEVICE_MEMORY_PROPERTIES: u32 = 0x7;
const DEVICE_PROPERTY_FLAG_INTEGRATED: u32 = 1 << 0;
const DEVICE_PROPERTY_FLAG_SUBDEVICE: u32 = 1 << 1;
/// More devices than any machine carries; a longer list is cut here rather than trusted.
const MOST: u32 = 64;

type Handle = *mut c_void;

// The prototypes, from `ze_api.h`.
type Init = unsafe extern "C" fn(u32) -> i32;
type DriverGet = unsafe extern "C" fn(*mut u32, *mut Handle) -> i32;
type DeviceGet = unsafe extern "C" fn(Handle, *mut u32, *mut Handle) -> i32;
type DeviceGetProperties = unsafe extern "C" fn(Handle, *mut DeviceProperties) -> i32;
type DeviceGetMemoryProperties =
    unsafe extern "C" fn(Handle, *mut u32, *mut DeviceMemoryProperties) -> i32;

#[repr(C)]
#[derive(Clone, Copy)]
struct DeviceProperties {
    s_type: u32,
    p_next: *mut c_void,
    device_type: u32,
    vendor_id: u32,
    device_id: u32,
    flags: u32,
    subdevice_id: u32,
    core_clock_rate: u32,
    max_mem_alloc_size: u64,
    max_hardware_contexts: u32,
    max_command_queue_priority: u32,
    num_threads_per_eu: u32,
    physical_eu_simd_width: u32,
    num_eus_per_subslice: u32,
    num_subslices_per_slice: u32,
    num_slices: u32,
    timer_resolution: u64,
    timestamp_valid_bits: u32,
    kernel_timestamp_valid_bits: u32,
    uuid: [u8; 16],
    name: [c_char; 256],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DeviceMemoryProperties {
    s_type: u32,
    p_next: *mut c_void,
    flags: u32,
    max_clock_rate: u32,
    max_bus_width: u32,
    total_size: u64,
    name: [c_char; 256],
}

/// A zeroed value of one of the plain structures above.
fn zeroed<T>() -> T {
    // SAFETY: both structures are `repr(C)` and made of integers, byte arrays and a raw pointer,
    // for all of which all-zero bits are a valid value.
    unsafe { std::mem::zeroed() }
}

struct Functions {
    driver_get: DriverGet,
    device_get: DeviceGet,
    properties: DeviceGetProperties,
    memory: DeviceGetMemoryProperties,
}

/// Lists a handle array the interface's two-call way: the count, then the handles.
fn handles(list: impl Fn(*mut u32, *mut Handle) -> i32) -> Vec<Handle> {
    let mut count = 0u32;
    if list(&raw mut count, std::ptr::null_mut()) != SUCCESS || count == 0 {
        return Vec::new();
    }
    count = count.min(MOST);
    let mut found: Vec<Handle> = vec![std::ptr::null_mut(); count as usize];
    if list(&raw mut count, found.as_mut_ptr()) != SUCCESS {
        return Vec::new();
    }
    found.truncate(count as usize);
    found.retain(|handle| !handle.is_null());
    found
}

/// Asks the loader for every device it lists. Never fails: an absent loader is a fact.
pub fn read() -> Reading {
    let library = match open(LOADER) {
        Ok(library) => library,
        Err(Unavailable::Absent) => return Reading::Absent,
        Err(Unavailable::MissingFunction) => {
            return Reading::Failed("the loader could not be opened".to_owned());
        }
    };
    let found = (|| {
        Some((
            function::<Init>(library, b"zeInit\0").ok()?,
            Functions {
                driver_get: function(library, b"zeDriverGet\0").ok()?,
                device_get: function(library, b"zeDeviceGet\0").ok()?,
                properties: function(library, b"zeDeviceGetProperties\0").ok()?,
                memory: function(library, b"zeDeviceGetMemoryProperties\0").ok()?,
            },
        ))
    })();
    let Some((init, functions)) = found else {
        return Reading::Failed("the loader lacks a function the probe calls".to_owned());
    };
    // SAFETY: no flags asks for every driver type; the call has no other argument.
    let status = unsafe { init(0) };
    if status != SUCCESS {
        return Reading::Failed(format!("initialising returned {status}"));
    }

    let mut devices = Vec::new();
    // SAFETY: the outputs are a local count and an array of that many slots (see `handles`).
    let drivers = handles(|count, out| unsafe { (functions.driver_get)(count, out) });
    for driver in drivers {
        // SAFETY: as above; the driver handle came from the loader and stays valid.
        let roots = handles(|count, out| unsafe { (functions.device_get)(driver, count, out) });
        for handle in roots {
            if let Some(device) = device(&functions, handle) {
                devices.push(device);
            }
        }
    }
    Reading::Listed(devices)
}

fn device(functions: &Functions, handle: Handle) -> Option<Device> {
    let mut properties: DeviceProperties = zeroed();
    properties.s_type = STRUCTURE_TYPE_DEVICE_PROPERTIES;
    // SAFETY: the handle came from the loader; the output is a local with its type tag.
    if unsafe { (functions.properties)(handle, &raw mut properties) } != SUCCESS {
        return None;
    }
    if properties.flags & DEVICE_PROPERTY_FLAG_SUBDEVICE != 0 {
        // Only root devices: a sub-device is part of a card already listed, not a second card.
        return None;
    }

    let mut count = 0u32;
    // SAFETY: a null array asks for the count.
    let counted =
        unsafe { (functions.memory)(handle, &raw mut count, std::ptr::null_mut()) } == SUCCESS;
    let mut memory_bytes = None;
    if counted && count > 0 {
        let mut blank: DeviceMemoryProperties = zeroed();
        blank.s_type = STRUCTURE_TYPE_DEVICE_MEMORY_PROPERTIES;
        let mut all = vec![blank; count.min(MOST) as usize];
        let mut count = u32::try_from(all.len()).unwrap_or(0);
        // SAFETY: `all` holds `count` entries, each with its type tag; the call writes at most
        // that many and says how many.
        if unsafe { (functions.memory)(handle, &raw mut count, all.as_mut_ptr()) } == SUCCESS {
            all.truncate(count as usize);
            memory_bytes = Some(all.iter().map(|one| one.total_size).sum());
        }
    }

    let cores = properties
        .num_slices
        .checked_mul(properties.num_subslices_per_slice)
        .filter(|cores| *cores > 0);
    Some(Device {
        device_type: DeviceType::from_raw(properties.device_type),
        vendor_id: properties.vendor_id,
        device_id: properties.device_id,
        integrated: properties.flags & DEVICE_PROPERTY_FLAG_INTEGRATED != 0,
        name: fixed_text(&properties.name),
        core_count: cores,
        memory_bytes,
    })
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use std::mem::offset_of;

    #[test]
    fn every_structure_has_the_layout_of_the_header() {
        assert_eq!(offset_of!(DeviceProperties, device_type), 16);
        assert_eq!(offset_of!(DeviceProperties, flags), 28);
        assert_eq!(offset_of!(DeviceProperties, max_mem_alloc_size), 40);
        assert_eq!(offset_of!(DeviceProperties, num_subslices_per_slice), 68);
        assert_eq!(offset_of!(DeviceProperties, num_slices), 72);
        assert_eq!(offset_of!(DeviceProperties, timer_resolution), 80);
        assert_eq!(offset_of!(DeviceProperties, uuid), 96);
        assert_eq!(offset_of!(DeviceProperties, name), 112);
        assert_eq!(size_of::<DeviceProperties>(), 368);
        assert_eq!(offset_of!(DeviceMemoryProperties, total_size), 32);
        assert_eq!(offset_of!(DeviceMemoryProperties, name), 40);
        assert_eq!(size_of::<DeviceMemoryProperties>(), 296);
    }

    #[test]
    fn reading_this_machine_never_fails() {
        match read() {
            Reading::Absent | Reading::Failed(_) => {}
            Reading::Listed(devices) => assert!(devices.len() <= MOST as usize),
        }
    }
}
