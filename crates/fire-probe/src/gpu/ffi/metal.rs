// SPDX-License-Identifier: Apache-2.0
//! Metal and the Objective-C runtime, opened at run time (spec F02, D-F02-42). macOS.
//!
//! Neither is linked: both are opened by absolute system path, so the macOS builds keep
//! cross-building from Linux with no Apple kit (spec F17, D-F17-4). Every device is asked for —
//! `MTLCopyAllDevices`, which returns a retained array (spec F02, D-F02-62) — inside an
//! autorelease pool; each is asked for its name, its recommended working-set size, whether its
//! memory is unified, whether it is the low-power one or can be unplugged, and which families it
//! supports; then the array is released once. The devices are the array's: none is released by
//! itself.
//!
//! Every message is sent through the runtime's dispatch function cast to the **exact** signature
//! of that message: the ARM64 calling convention passes arguments by their declared types, and a
//! variadic or wrongly typed call reads garbage.
#![allow(unsafe_code)]

use std::ffi::{c_char, c_void};

use crate::gpu::apple::{MetalDevice, MetalReading};
use crate::gpu::ffi::{Unavailable, function, open};

const RUNTIME: &[&str] = &["/usr/lib/libobjc.A.dylib"];
const METAL: &[&str] = &["/System/Library/Frameworks/Metal.framework/Metal"];
/// Apple's documentation of `MTLCreateSystemDefaultDevice`: on macOS the system provides a default
/// device only to a process that has Core Graphics loaded, which a command-line program does not
/// by default. Fire is one, so the framework is opened (and, like every library here, kept) before
/// the device is asked for. Its absence is not a failure: the call is then made as it would be.
const CORE_GRAPHICS: &[&str] = &["/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics"];

/// `MTLGPUFamilyApple1` is 1001; the families are numbered up from it.
const FAMILY_APPLE_FIRST: isize = 1001;
/// The highest Apple family the probe asks about; a newer device answers yes to this one too.
const FAMILY_APPLE_LAST: isize = 1010;
/// `MTLGPUFamilyMac2`.
const FAMILY_MAC2: isize = 2002;

type Object = *mut c_void;
type Selector = *mut c_void;

// The prototypes, from the runtime's and the framework's headers.
type RegisterName = unsafe extern "C" fn(*const c_char) -> Selector;
type PoolPush = unsafe extern "C" fn() -> *mut c_void;
type PoolPop = unsafe extern "C" fn(*mut c_void);
type CopyAllDevices = unsafe extern "C" fn() -> Object;
type AnyFunction = unsafe extern "C" fn();
// The dispatch function, one type per message shape the probe sends.
type SendObject = unsafe extern "C" fn(Object, Selector) -> Object;
type SendText = unsafe extern "C" fn(Object, Selector) -> *const c_char;
type SendU64 = unsafe extern "C" fn(Object, Selector) -> u64;
type SendBool = unsafe extern "C" fn(Object, Selector) -> u8;
type SendBoolWithInteger = unsafe extern "C" fn(Object, Selector, isize) -> u8;
type SendObjectWithIndex = unsafe extern "C" fn(Object, Selector, usize) -> Object;
type SendNothing = unsafe extern "C" fn(Object, Selector);

/// The runtime's functions, looked up once.
struct Runtime {
    register: RegisterName,
    dispatch: AnyFunction,
}

impl Runtime {
    fn selector(&self, name: &std::ffi::CStr) -> Selector {
        // SAFETY: the name is a NUL-terminated constant; registering a selector name that exists
        // returns the runtime's own selector for it.
        unsafe { (self.register)(name.as_ptr()) }
    }

    /// The dispatch function as one message shape.
    fn send<T: Copy>(&self) -> T {
        debug_assert_eq!(size_of::<T>(), size_of::<AnyFunction>());
        // SAFETY: every function pointer has the same size and representation; the caller names
        // the exact signature of the message it sends, which is what the dispatch function
        // requires of a cast.
        unsafe { std::mem::transmute_copy::<AnyFunction, T>(&self.dispatch) }
    }
}

/// Asks Metal for every device. Never fails: an absent framework is a fact.
pub fn read() -> MetalReading {
    let (runtime, metal) = match (open(RUNTIME), open(METAL)) {
        (Ok(runtime), Ok(metal)) => (runtime, metal),
        (Err(Unavailable::MissingFunction), _) | (_, Err(Unavailable::MissingFunction)) => {
            return MetalReading::Failed("the framework could not be opened".to_owned());
        }
        _ => return MetalReading::Absent,
    };
    let found = (|| {
        Some((
            Runtime {
                register: function(runtime, b"sel_registerName\0").ok()?,
                dispatch: function(runtime, b"objc_msgSend\0").ok()?,
            },
            function::<PoolPush>(runtime, b"objc_autoreleasePoolPush\0").ok()?,
            function::<PoolPop>(runtime, b"objc_autoreleasePoolPop\0").ok()?,
            function::<CopyAllDevices>(metal, b"MTLCopyAllDevices\0").ok()?,
        ))
    })();
    let Some((runtime, push, pop, copy_all)) = found else {
        return MetalReading::Failed("a function the probe calls is missing".to_owned());
    };
    // See `CORE_GRAPHICS`: loaded for its effect on the devices a process is given, and never
    // called.
    let _ = open(CORE_GRAPHICS);

    // SAFETY: a pool pushed here is popped below on every path, on this thread.
    let pool = unsafe { push() };
    // SAFETY: the function takes nothing and returns a retained array, or null.
    let array = unsafe { copy_all() };
    let reading = if array.is_null() {
        MetalReading::Failed("the system gave no list of devices".to_owned())
    } else {
        let count: SendU64 = runtime.send();
        let at: SendObjectWithIndex = runtime.send();
        // SAFETY: `count` takes nothing and returns the array's length as an unsigned integer.
        let length = unsafe { count(array, runtime.selector(c"count")) };
        let mut devices = Vec::new();
        let index_of = runtime.selector(c"objectAtIndex:");
        for index in 0..usize::try_from(length).unwrap_or(0).min(MAX_DEVICES) {
            // SAFETY: the index is below the array's length; the device returned is the array's
            // and stays alive while the array does.
            let device = unsafe { at(array, index_of, index) };
            if !device.is_null() {
                devices.push(describe(&runtime, device));
            }
        }
        let release: SendNothing = runtime.send();
        // SAFETY: the array was returned retained by the copy call and is not used after this
        // message; its devices are not used after it either.
        unsafe { release(array, runtime.selector(c"release")) };
        if devices.is_empty() {
            MetalReading::Failed("the system has no Metal device".to_owned())
        } else {
            MetalReading::Devices(devices)
        }
    };
    // SAFETY: the pool pushed above, popped once, on the same thread.
    unsafe { pop(pool) };
    reading
}

/// More devices than any Mac has carried; a longer list is read no further.
const MAX_DEVICES: usize = 16;

fn describe(runtime: &Runtime, device: Object) -> MetalDevice {
    let send_object: SendObject = runtime.send();
    let send_text: SendText = runtime.send();
    let send_u64: SendU64 = runtime.send();
    let send_bool: SendBool = runtime.send();
    let supports: SendBoolWithInteger = runtime.send();

    // SAFETY: `name` takes nothing and returns an autoreleased string object, kept alive by the
    // pool around this call; `UTF8String` returns a pointer into it, copied out at once.
    let name = unsafe {
        let text = send_object(device, runtime.selector(c"name"));
        if text.is_null() {
            None
        } else {
            let bytes = send_text(text, runtime.selector(c"UTF8String"));
            (!bytes.is_null()).then(|| {
                std::ffi::CStr::from_ptr(bytes)
                    .to_string_lossy()
                    .into_owned()
            })
        }
    };
    // SAFETY: both messages take nothing and return a plain number on every system the builds
    // target (macOS 14, D-F17-2).
    let working_set =
        unsafe { send_u64(device, runtime.selector(c"recommendedMaxWorkingSetSize")) };
    // SAFETY: as above.
    let unified = unsafe { send_bool(device, runtime.selector(c"hasUnifiedMemory")) } != 0;
    // SAFETY: both take nothing and return a yes or no on every system the builds target.
    let low_power = unsafe { send_bool(device, runtime.selector(c"isLowPower")) } != 0;
    // SAFETY: as above.
    let removable = unsafe { send_bool(device, runtime.selector(c"isRemovable")) } != 0;

    let asks = runtime.selector(c"supportsFamily:");
    let mut family = None;
    for number in (FAMILY_APPLE_FIRST..=FAMILY_APPLE_LAST).rev() {
        // SAFETY: the message takes one integer family and returns a yes or no; a family the
        // system does not know is a no.
        if unsafe { supports(device, asks, number) } != 0 {
            family = Some(format!("apple{}", number - FAMILY_APPLE_FIRST + 1));
            break;
        }
    }
    // SAFETY: as above.
    if family.is_none() && unsafe { supports(device, asks, FAMILY_MAC2) } != 0 {
        family = Some("mac2".to_owned());
    }

    MetalDevice {
        name: name.and_then(|name| crate::text::non_empty(&name)),
        working_set_bytes: Some(working_set),
        unified: Some(unified),
        low_power: Some(low_power),
        removable: Some(removable),
        family,
    }
}
