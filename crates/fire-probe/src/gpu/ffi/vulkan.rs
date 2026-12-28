// SPDX-License-Identifier: Apache-2.0
//! The Vulkan loader's calls (spec F02, D-F02-39). Windows and Linux.
//!
//! An instance is created with no layer and no extension of the probe's own, the physical devices
//! are listed and read, and the instance is destroyed. No logical device is created, nothing is
//! allocated and nothing is submitted. A structure the device did not announce is never chained:
//! that is invalid use, and some drivers crash on it.
//!
//! Every structure below follows `vulkan_core.h`; the layout tests at the bottom hold each one to
//! the size and offsets that header gives for a 64-bit target.
#![allow(unsafe_code)]

use std::ffi::{c_char, c_void};

use fire_types::GpuMemoryHeap;

use crate::gpu::ffi::{Unavailable, fixed_text, function, open};
use crate::gpu::vulkan::{Device, DeviceType, Reading, version_text};

/// The loader's file, per platform.
#[cfg(windows)]
const LOADER: &[&str] = &["vulkan-1.dll"];
#[cfg(not(windows))]
const LOADER: &[&str] = &["libvulkan.so.1"];

const SUCCESS: i32 = 0;
/// A list was longer than the space given; what fits was written.
const INCOMPLETE: i32 = 5;
const API_1_0: u32 = 1 << 22;
const API_1_1: u32 = (1 << 22) | (1 << 12);
const API_1_2: u32 = (1 << 22) | (2 << 12);

const STRUCTURE_TYPE_APPLICATION_INFO: u32 = 0;
const STRUCTURE_TYPE_INSTANCE_CREATE_INFO: u32 = 1;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2: u32 = 1_000_059_001;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_PROPERTIES_2: u32 = 1_000_059_006;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES: u32 = 1_000_071_004;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_DRIVER_PROPERTIES: u32 = 1_000_196_000;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_PCI_BUS_INFO_PROPERTIES: u32 = 1_000_212_000;
const STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_BUDGET_PROPERTIES: u32 = 1_000_237_000;
const MEMORY_HEAP_DEVICE_LOCAL: u32 = 0x1;

type Instance = *mut c_void;
type PhysicalDevice = *mut c_void;
type VoidFunction = Option<unsafe extern "system" fn()>;

// The prototypes, from `vulkan_core.h`.
type GetInstanceProcAddr = unsafe extern "system" fn(Instance, *const c_char) -> VoidFunction;
type EnumerateInstanceVersion = unsafe extern "system" fn(*mut u32) -> i32;
type CreateInstance =
    unsafe extern "system" fn(*const InstanceCreateInfo, *const c_void, *mut Instance) -> i32;
type DestroyInstance = unsafe extern "system" fn(Instance, *const c_void);
type EnumeratePhysicalDevices =
    unsafe extern "system" fn(Instance, *mut u32, *mut PhysicalDevice) -> i32;
type GetPhysicalDeviceProperties =
    unsafe extern "system" fn(PhysicalDevice, *mut PhysicalDeviceProperties);
type GetPhysicalDeviceProperties2 =
    unsafe extern "system" fn(PhysicalDevice, *mut PhysicalDeviceProperties2);
type GetPhysicalDeviceMemoryProperties =
    unsafe extern "system" fn(PhysicalDevice, *mut PhysicalDeviceMemoryProperties);
type GetPhysicalDeviceMemoryProperties2 =
    unsafe extern "system" fn(PhysicalDevice, *mut PhysicalDeviceMemoryProperties2);
type EnumerateDeviceExtensionProperties = unsafe extern "system" fn(
    PhysicalDevice,
    *const c_char,
    *mut u32,
    *mut ExtensionProperties,
) -> i32;

#[repr(C)]
struct ApplicationInfo {
    s_type: u32,
    p_next: *const c_void,
    p_application_name: *const c_char,
    application_version: u32,
    p_engine_name: *const c_char,
    engine_version: u32,
    api_version: u32,
}

#[repr(C)]
struct InstanceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    p_application_info: *const ApplicationInfo,
    enabled_layer_count: u32,
    pp_enabled_layer_names: *const *const c_char,
    enabled_extension_count: u32,
    pp_enabled_extension_names: *const *const c_char,
}

/// The head of `VkPhysicalDeviceProperties`. The limits and the sparse properties that follow are
/// kept as opaque space of the right size, because the probe reads none of them.
#[repr(C)]
#[derive(Clone, Copy)]
struct PhysicalDeviceProperties {
    api_version: u32,
    driver_version: u32,
    vendor_id: u32,
    device_id: u32,
    device_type: i32,
    device_name: [c_char; 256],
    pipeline_cache_uuid: [u8; 16],
    limits_and_sparse: [u64; 66],
}

#[repr(C)]
struct PhysicalDeviceProperties2 {
    s_type: u32,
    p_next: *mut c_void,
    properties: PhysicalDeviceProperties,
}

#[repr(C)]
struct PhysicalDeviceIdProperties {
    s_type: u32,
    p_next: *mut c_void,
    device_uuid: [u8; 16],
    driver_uuid: [u8; 16],
    device_luid: [u8; 8],
    device_node_mask: u32,
    device_luid_valid: u32,
}

#[repr(C)]
struct PhysicalDeviceDriverProperties {
    s_type: u32,
    p_next: *mut c_void,
    driver_id: u32,
    driver_name: [c_char; 256],
    driver_info: [c_char; 256],
    conformance_version: [u8; 4],
}

#[repr(C)]
struct PhysicalDevicePciBusInfo {
    s_type: u32,
    p_next: *mut c_void,
    pci_domain: u32,
    pci_bus: u32,
    pci_device: u32,
    pci_function: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MemoryType {
    property_flags: u32,
    heap_index: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MemoryHeap {
    size: u64,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
#[allow(clippy::struct_field_names, reason = "the header's own field names")]
struct PhysicalDeviceMemoryProperties {
    memory_type_count: u32,
    memory_types: [MemoryType; 32],
    memory_heap_count: u32,
    memory_heaps: [MemoryHeap; 16],
}

#[repr(C)]
struct PhysicalDeviceMemoryProperties2 {
    s_type: u32,
    p_next: *mut c_void,
    memory_properties: PhysicalDeviceMemoryProperties,
}

#[repr(C)]
struct PhysicalDeviceMemoryBudgetProperties {
    s_type: u32,
    p_next: *mut c_void,
    heap_budget: [u64; 16],
    heap_usage: [u64; 16],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ExtensionProperties {
    extension_name: [c_char; 256],
    spec_version: u32,
}

/// A zeroed value of one of the plain structures above.
fn zeroed<T>() -> T {
    // SAFETY: every structure this is used for is `repr(C)` and made of integers, byte arrays and
    // raw pointers, for all of which all-zero bits are a valid value (a null pointer included).
    unsafe { std::mem::zeroed() }
}

/// The functions an instance needs, looked up once.
struct Functions {
    enumerate_physical_devices: EnumeratePhysicalDevices,
    get_properties: GetPhysicalDeviceProperties,
    get_properties2: Option<GetPhysicalDeviceProperties2>,
    get_memory: GetPhysicalDeviceMemoryProperties,
    get_memory2: Option<GetPhysicalDeviceMemoryProperties2>,
    enumerate_extensions: EnumerateDeviceExtensionProperties,
}

/// Looks up one function through the loader's own lookup, as the interface asks.
fn lookup<T: Copy>(gipa: GetInstanceProcAddr, instance: Instance, name: &[u8]) -> Option<T> {
    debug_assert_eq!(name.last(), Some(&0), "a function name is NUL-terminated");
    debug_assert_eq!(size_of::<T>(), size_of::<unsafe extern "system" fn()>());
    // SAFETY: `name` is NUL-terminated; `instance` is null or an instance this module created and
    // has not destroyed.
    let found = unsafe { gipa(instance, name.as_ptr().cast()) }?;
    // SAFETY: the caller names `T` as the function's prototype from the header, and every
    // function pointer has the same size and representation.
    Some(unsafe { std::mem::transmute_copy::<unsafe extern "system" fn(), T>(&found) })
}

/// The instance version the loader reported when it was last asked (spec F02, D-F02-56). Set
/// by [`read`], on the reader's own thread, and read once the readers are done.
static LOADER_VERSION: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

/// The instance version the loader reported, packed as the interface packs it. `None`: no
/// loader answered, or it is a 1.0 loader, which has no such call.
pub fn loader_version() -> Option<u32> {
    LOADER_VERSION.get().copied()
}

/// Keeps the version a reader's child reported, as if this process had asked the loader
/// (spec F02, D-F02-57).
pub fn remember_loader_version(version: u32) {
    let _ = LOADER_VERSION.set(version);
}

/// Asks the loader for every graphics device it lists. Never fails: an absent loader is a fact.
pub fn read() -> Reading {
    let library = match open(LOADER) {
        Ok(library) => library,
        Err(Unavailable::Absent) => return Reading::Absent,
        Err(Unavailable::MissingFunction) => {
            return Reading::Failed("the loader could not be opened".to_owned());
        }
    };
    let Ok(gipa) = function::<GetInstanceProcAddr>(library, b"vkGetInstanceProcAddr\0") else {
        return Reading::Failed("the loader exports no vkGetInstanceProcAddr".to_owned());
    };

    let mut version = API_1_0;
    if let Some(enumerate) = lookup::<EnumerateInstanceVersion>(
        gipa,
        std::ptr::null_mut(),
        b"vkEnumerateInstanceVersion\0",
    ) {
        let mut offered = 0u32;
        // SAFETY: the output is a local this frame owns.
        if unsafe { enumerate(&raw mut offered) } == SUCCESS {
            let _ = LOADER_VERSION.set(offered);
            if offered >= API_1_1 {
                version = API_1_1;
            }
        }
    }
    let Some(create) = lookup::<CreateInstance>(gipa, std::ptr::null_mut(), b"vkCreateInstance\0")
    else {
        return Reading::Failed("the loader offers no vkCreateInstance".to_owned());
    };

    let application = ApplicationInfo {
        s_type: STRUCTURE_TYPE_APPLICATION_INFO,
        p_next: std::ptr::null(),
        p_application_name: c"ever-fire-probe".as_ptr(),
        application_version: 0,
        p_engine_name: std::ptr::null(),
        engine_version: 0,
        api_version: version,
    };
    let info = InstanceCreateInfo {
        s_type: STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
        p_next: std::ptr::null(),
        flags: 0,
        p_application_info: &raw const application,
        enabled_layer_count: 0,
        pp_enabled_layer_names: std::ptr::null(),
        enabled_extension_count: 0,
        pp_enabled_extension_names: std::ptr::null(),
    };
    let mut instance: Instance = std::ptr::null_mut();
    // SAFETY: both structures live on this frame for the whole call and point only at each other
    // and at a static string; no allocator is passed, so the loader uses its own.
    let created = unsafe { create(&raw const info, std::ptr::null(), &raw mut instance) };
    if created != SUCCESS || instance.is_null() {
        return Reading::Failed(format!("creating an instance returned {created}"));
    }

    let reading = match functions(gipa, instance, version) {
        Some(functions) => Reading::Listed(devices(&functions, instance, version)),
        None => Reading::Failed("the instance offers no device query".to_owned()),
    };
    if let Some(destroy) = lookup::<DestroyInstance>(gipa, instance, b"vkDestroyInstance\0") {
        // SAFETY: the instance was created above, no child object of it exists, and it is not
        // used after this call.
        unsafe { destroy(instance, std::ptr::null()) };
    }
    reading
}

fn functions(gipa: GetInstanceProcAddr, instance: Instance, version: u32) -> Option<Functions> {
    let newer = version >= API_1_1;
    Some(Functions {
        enumerate_physical_devices: lookup(gipa, instance, b"vkEnumeratePhysicalDevices\0")?,
        get_properties: lookup(gipa, instance, b"vkGetPhysicalDeviceProperties\0")?,
        get_properties2: newer
            .then(|| lookup(gipa, instance, b"vkGetPhysicalDeviceProperties2\0"))
            .flatten(),
        get_memory: lookup(gipa, instance, b"vkGetPhysicalDeviceMemoryProperties\0")?,
        get_memory2: newer
            .then(|| lookup(gipa, instance, b"vkGetPhysicalDeviceMemoryProperties2\0"))
            .flatten(),
        enumerate_extensions: lookup(gipa, instance, b"vkEnumerateDeviceExtensionProperties\0")?,
    })
}

fn devices(functions: &Functions, instance: Instance, instance_version: u32) -> Vec<Device> {
    let mut count = 0u32;
    // SAFETY: asking for the count with no output array is how the call is documented.
    let status = unsafe {
        (functions.enumerate_physical_devices)(instance, &raw mut count, std::ptr::null_mut())
    };
    if status != SUCCESS || count == 0 {
        return Vec::new();
    }
    let mut handles: Vec<PhysicalDevice> = vec![std::ptr::null_mut(); count as usize];
    // SAFETY: `handles` holds `count` writable slots; the call writes at most that many and says
    // how many it wrote.
    let status = unsafe {
        (functions.enumerate_physical_devices)(instance, &raw mut count, handles.as_mut_ptr())
    };
    if status != SUCCESS && status != INCOMPLETE {
        return Vec::new();
    }
    handles.truncate(count as usize);
    handles
        .into_iter()
        .filter(|handle| !handle.is_null())
        .map(|handle| device(functions, handle, instance_version))
        .collect()
}

fn device(functions: &Functions, handle: PhysicalDevice, instance_version: u32) -> Device {
    let mut properties: PhysicalDeviceProperties = zeroed();
    // SAFETY: the handle came from the instance, which is alive; the output is a local of the
    // structure's full size.
    unsafe { (functions.get_properties)(handle, &raw mut properties) };
    let extensions = extensions(functions, handle);
    let offers = |name: &str| extensions.iter().any(|known| known == name);
    let newer = instance_version >= API_1_1 && properties.api_version >= API_1_1;

    let mut luid = None;
    let mut uuid = None;
    let mut driver_info = None;
    let mut pci_address = None;
    if newer && let Some(get_properties2) = functions.get_properties2 {
        let mut id: PhysicalDeviceIdProperties = zeroed();
        id.s_type = STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES;
        let mut driver: PhysicalDeviceDriverProperties = zeroed();
        driver.s_type = STRUCTURE_TYPE_PHYSICAL_DEVICE_DRIVER_PROPERTIES;
        let mut bus: PhysicalDevicePciBusInfo = zeroed();
        bus.s_type = STRUCTURE_TYPE_PHYSICAL_DEVICE_PCI_BUS_INFO_PROPERTIES;
        let wants_driver = properties.api_version >= API_1_2 || offers("VK_KHR_driver_properties");
        let wants_bus = offers("VK_EXT_pci_bus_info");

        // The chain: the identifier properties always (version 1.1), then each optional
        // structure only when the device announced it.
        let mut next: *mut c_void = std::ptr::null_mut();
        if wants_bus {
            bus.p_next = next;
            next = (&raw mut bus).cast();
        }
        if wants_driver {
            driver.p_next = next;
            next = (&raw mut driver).cast();
        }
        id.p_next = next;
        let mut all: PhysicalDeviceProperties2 = zeroed();
        all.s_type = STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
        all.p_next = (&raw mut id).cast();
        // SAFETY: every structure in the chain is a local of this frame with its own type tag,
        // and each one is chained only when the device announced it.
        unsafe { get_properties2(handle, &raw mut all) };
        if id.device_luid_valid != 0 {
            luid = Some(id.device_luid);
        }
        if id.device_uuid != [0; 16] {
            uuid = Some(id.device_uuid);
        }
        if wants_driver {
            driver_info = fixed_text(&driver.driver_info);
        }
        if wants_bus {
            pci_address = Some(format!(
                "{:04x}:{:02x}:{:02x}.{:x}",
                bus.pci_domain, bus.pci_bus, bus.pci_device, bus.pci_function
            ));
        }
    }

    Device {
        name: fixed_text(&properties.device_name),
        vendor_id: properties.vendor_id,
        device_id: properties.device_id,
        device_type: DeviceType::from_raw(properties.device_type),
        api_version: version_text(properties.api_version),
        driver_info,
        luid,
        uuid,
        pci_address,
        heaps: heaps(functions, handle, newer && offers("VK_EXT_memory_budget")),
    }
}

/// The device's extension names.
fn extensions(functions: &Functions, handle: PhysicalDevice) -> Vec<String> {
    let mut count = 0u32;
    // SAFETY: a null layer name and a null output ask for the count, as documented.
    let status = unsafe {
        (functions.enumerate_extensions)(
            handle,
            std::ptr::null(),
            &raw mut count,
            std::ptr::null_mut(),
        )
    };
    if status != SUCCESS || count == 0 {
        return Vec::new();
    }
    let blank = ExtensionProperties {
        extension_name: [0; 256],
        spec_version: 0,
    };
    let mut list = vec![blank; count as usize];
    // SAFETY: `list` holds `count` writable entries; the call writes at most that many.
    let status = unsafe {
        (functions.enumerate_extensions)(
            handle,
            std::ptr::null(),
            &raw mut count,
            list.as_mut_ptr(),
        )
    };
    if status != SUCCESS && status != INCOMPLETE {
        return Vec::new();
    }
    list.truncate(count as usize);
    list.iter()
        .filter_map(|extension| fixed_text(&extension.extension_name))
        .collect()
}

/// The device's memory heaps, with the budget chained only where the device offers it.
fn heaps(functions: &Functions, handle: PhysicalDevice, budget: bool) -> Vec<GpuMemoryHeap> {
    let mut budgets: PhysicalDeviceMemoryBudgetProperties = zeroed();
    budgets.s_type = STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_BUDGET_PROPERTIES;
    let get_memory2 = functions.get_memory2.filter(|_| budget);
    let properties = if let Some(get_memory2) = get_memory2 {
        let mut all: PhysicalDeviceMemoryProperties2 = zeroed();
        all.s_type = STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_PROPERTIES_2;
        all.p_next = (&raw mut budgets).cast();
        // SAFETY: both structures are locals with their type tags; the budget structure is
        // chained because the device announced the extension that defines it.
        unsafe { get_memory2(handle, &raw mut all) };
        all.memory_properties
    } else {
        let mut properties: PhysicalDeviceMemoryProperties = zeroed();
        // SAFETY: the output is a local of the structure's full size.
        unsafe { (functions.get_memory)(handle, &raw mut properties) };
        properties
    };
    let read_budget = get_memory2.is_some();
    let count = (properties.memory_heap_count as usize).min(properties.memory_heaps.len());
    (0..count)
        .map(|index| GpuMemoryHeap {
            size_bytes: properties.memory_heaps[index].size,
            device_local: properties.memory_heaps[index].flags & MEMORY_HEAP_DEVICE_LOCAL != 0,
            budget_bytes: read_budget.then_some(budgets.heap_budget[index]),
            usage_bytes: read_budget.then_some(budgets.heap_usage[index]),
        })
        .collect()
}

// ── the allocation test (spec F02, D-F02-48) ───────────────────────────────────

const STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO: u32 = 2;
const STRUCTURE_TYPE_DEVICE_CREATE_INFO: u32 = 3;
const STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO: u32 = 5;
const MEMORY_PROPERTY_DEVICE_LOCAL: u32 = 0x1;
/// The size of one allocation: large enough that a few dozen reach a card's budget, small enough
/// that a driver's own limit on one allocation is never what stops the test.
const BLOCK_BYTES: u64 = 256 << 20;

type LogicalDevice = *mut c_void;
type DeviceMemory = u64;
type GetDeviceProcAddr = unsafe extern "system" fn(LogicalDevice, *const c_char) -> VoidFunction;
type GetQueueFamilyProperties =
    unsafe extern "system" fn(PhysicalDevice, *mut u32, *mut QueueFamilyProperties);
type CreateDevice = unsafe extern "system" fn(
    PhysicalDevice,
    *const DeviceCreateInfo,
    *const c_void,
    *mut LogicalDevice,
) -> i32;
type DestroyDevice = unsafe extern "system" fn(LogicalDevice, *const c_void);
type AllocateMemory = unsafe extern "system" fn(
    LogicalDevice,
    *const MemoryAllocateInfo,
    *const c_void,
    *mut DeviceMemory,
) -> i32;
type FreeMemory = unsafe extern "system" fn(LogicalDevice, DeviceMemory, *const c_void);

#[repr(C)]
#[derive(Clone, Copy)]
struct QueueFamilyProperties {
    queue_flags: u32,
    queue_count: u32,
    timestamp_valid_bits: u32,
    min_image_transfer_granularity: [u32; 3],
}

#[repr(C)]
struct DeviceQueueCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    queue_family_index: u32,
    queue_count: u32,
    p_queue_priorities: *const f32,
}

#[repr(C)]
struct DeviceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    queue_create_info_count: u32,
    p_queue_create_infos: *const DeviceQueueCreateInfo,
    enabled_layer_count: u32,
    pp_enabled_layer_names: *const *const c_char,
    enabled_extension_count: u32,
    pp_enabled_extension_names: *const *const c_char,
    p_enabled_features: *const c_void,
}

#[repr(C)]
struct MemoryAllocateInfo {
    s_type: u32,
    p_next: *const c_void,
    allocation_size: u64,
    memory_type_index: u32,
}

/// Allocates up to `bytes` of device-local memory on the one physical device with these vendor and
/// device identifiers, in blocks, frees all of it, and says how much it got. `None` when no single
/// device has them or the loader refused. **Allocates most of the
/// user's graphics memory for a moment**: reached only through `measure::gpu_allocation` with the
/// caller's explicit option (D-F02-48), and never by the test suite.
pub fn allocate(vendor_id: u32, device_id: u32, bytes: u64) -> Option<(u64, bool)> {
    let library = open(LOADER).ok()?;
    let gipa = function::<GetInstanceProcAddr>(library, b"vkGetInstanceProcAddr\0").ok()?;
    let create = lookup::<CreateInstance>(gipa, std::ptr::null_mut(), b"vkCreateInstance\0")?;
    let application = ApplicationInfo {
        s_type: STRUCTURE_TYPE_APPLICATION_INFO,
        p_next: std::ptr::null(),
        p_application_name: c"ever-fire-probe".as_ptr(),
        application_version: 0,
        p_engine_name: std::ptr::null(),
        engine_version: 0,
        api_version: API_1_0,
    };
    let info = InstanceCreateInfo {
        s_type: STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
        p_next: std::ptr::null(),
        flags: 0,
        p_application_info: &raw const application,
        enabled_layer_count: 0,
        pp_enabled_layer_names: std::ptr::null(),
        enabled_extension_count: 0,
        pp_enabled_extension_names: std::ptr::null(),
    };
    let mut instance: Instance = std::ptr::null_mut();
    // SAFETY: as in `read`: both structures live on this frame for the whole call.
    if unsafe { create(&raw const info, std::ptr::null(), &raw mut instance) } != SUCCESS
        || instance.is_null()
    {
        return None;
    }
    let result = allocate_on(gipa, instance, (vendor_id, device_id), bytes);
    if let Some(destroy) = lookup::<DestroyInstance>(gipa, instance, b"vkDestroyInstance\0") {
        // SAFETY: the instance was created above; its device was destroyed in `allocate_on`.
        unsafe { destroy(instance, std::ptr::null()) };
    }
    result
}

#[allow(
    clippy::too_many_lines,
    reason = "one call after another, each with its own reason; splitting them would scatter it"
)]
fn allocate_on(
    gipa: GetInstanceProcAddr,
    instance: Instance,
    ids: (u32, u32),
    bytes: u64,
) -> Option<(u64, bool)> {
    let functions = functions(gipa, instance, API_1_0)?;
    let mut count = 0u32;
    // SAFETY: asking for the count, as in `devices`.
    unsafe {
        (functions.enumerate_physical_devices)(instance, &raw mut count, std::ptr::null_mut())
    };
    let mut handles: Vec<PhysicalDevice> = vec![std::ptr::null_mut(); count as usize];
    // SAFETY: `handles` holds `count` slots.
    unsafe {
        (functions.enumerate_physical_devices)(instance, &raw mut count, handles.as_mut_ptr())
    };
    handles.truncate(count as usize);
    let matching: Vec<PhysicalDevice> = handles
        .into_iter()
        .filter(|handle| {
            let mut properties: PhysicalDeviceProperties = zeroed();
            // SAFETY: the handle came from the live instance; the output is a local.
            unsafe { (functions.get_properties)(*handle, &raw mut properties) };
            (properties.vendor_id, properties.device_id) == ids
        })
        .collect();
    let [physical] = matching.as_slice() else {
        return None;
    };
    let physical = *physical;

    let families: GetQueueFamilyProperties = lookup(
        gipa,
        instance,
        b"vkGetPhysicalDeviceQueueFamilyProperties\0",
    )?;
    let mut family_count = 0u32;
    // SAFETY: asking for the count with no output array.
    unsafe { families(physical, &raw mut family_count, std::ptr::null_mut()) };
    if family_count == 0 {
        return None;
    }

    let mut memory: PhysicalDeviceMemoryProperties = zeroed();
    // SAFETY: the output is a local of the structure's full size.
    unsafe { (functions.get_memory)(physical, &raw mut memory) };
    let types = (memory.memory_type_count as usize).min(memory.memory_types.len());
    let memory_type = (0..types)
        .find(|at| memory.memory_types[*at].property_flags & MEMORY_PROPERTY_DEVICE_LOCAL != 0)?;

    let priority = 1.0f32;
    let queue = DeviceQueueCreateInfo {
        s_type: STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
        p_next: std::ptr::null(),
        flags: 0,
        queue_family_index: 0,
        queue_count: 1,
        p_queue_priorities: &raw const priority,
    };
    let info = DeviceCreateInfo {
        s_type: STRUCTURE_TYPE_DEVICE_CREATE_INFO,
        p_next: std::ptr::null(),
        flags: 0,
        queue_create_info_count: 1,
        p_queue_create_infos: &raw const queue,
        enabled_layer_count: 0,
        pp_enabled_layer_names: std::ptr::null(),
        enabled_extension_count: 0,
        pp_enabled_extension_names: std::ptr::null(),
        p_enabled_features: std::ptr::null(),
    };
    let create_device: CreateDevice = lookup(gipa, instance, b"vkCreateDevice\0")?;
    let mut device: LogicalDevice = std::ptr::null_mut();
    // SAFETY: the structures live on this frame for the call; family 0 exists (counted above).
    if unsafe { create_device(physical, &raw const info, std::ptr::null(), &raw mut device) }
        != SUCCESS
        || device.is_null()
    {
        return None;
    }
    let device_lookup: GetDeviceProcAddr = lookup(gipa, instance, b"vkGetDeviceProcAddr\0")?;
    let device_function = |name: &[u8]| {
        // SAFETY: `name` is NUL-terminated and the device is alive.
        unsafe { device_lookup(device, name.as_ptr().cast()) }
    };
    let (Some(allocate), Some(free), Some(destroy)) = (
        device_function(b"vkAllocateMemory\0"),
        device_function(b"vkFreeMemory\0"),
        device_function(b"vkDestroyDevice\0"),
    ) else {
        return None;
    };
    // SAFETY: every function pointer has the same size; each is cast to its header prototype.
    let (allocate, free, destroy): (AllocateMemory, FreeMemory, DestroyDevice) = unsafe {
        (
            std::mem::transmute_copy(&allocate),
            std::mem::transmute_copy(&free),
            std::mem::transmute_copy(&destroy),
        )
    };

    let mut blocks: Vec<DeviceMemory> = Vec::new();
    let mut got = 0u64;
    let mut reached = true;
    while got < bytes {
        let size = BLOCK_BYTES.min(bytes - got);
        let request = MemoryAllocateInfo {
            s_type: STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
            p_next: std::ptr::null(),
            allocation_size: size,
            memory_type_index: u32::try_from(memory_type).unwrap_or(0),
        };
        let mut block: DeviceMemory = 0;
        // SAFETY: the request lives on this frame; the output is a local handle.
        if unsafe { allocate(device, &raw const request, std::ptr::null(), &raw mut block) }
            != SUCCESS
        {
            reached = false;
            break;
        }
        blocks.push(block);
        got += size;
    }
    for block in blocks {
        // SAFETY: each block was allocated above on this device and is freed once.
        unsafe { free(device, block, std::ptr::null()) };
    }
    // SAFETY: every block was freed above; the device is not used after this.
    unsafe { destroy(device, std::ptr::null()) };
    Some((got, reached))
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use std::mem::offset_of;

    #[test]
    fn every_structure_has_the_layout_of_the_header() {
        assert_eq!(size_of::<ApplicationInfo>(), 48);
        assert_eq!(offset_of!(ApplicationInfo, api_version), 44);
        assert_eq!(size_of::<InstanceCreateInfo>(), 64);
        assert_eq!(
            offset_of!(InstanceCreateInfo, pp_enabled_extension_names),
            56
        );

        assert_eq!(size_of::<PhysicalDeviceProperties>(), 824);
        assert_eq!(offset_of!(PhysicalDeviceProperties, device_type), 16);
        assert_eq!(offset_of!(PhysicalDeviceProperties, device_name), 20);
        assert_eq!(
            offset_of!(PhysicalDeviceProperties, pipeline_cache_uuid),
            276
        );
        assert_eq!(offset_of!(PhysicalDeviceProperties, limits_and_sparse), 296);
        assert_eq!(size_of::<PhysicalDeviceProperties2>(), 840);
        assert_eq!(offset_of!(PhysicalDeviceProperties2, properties), 16);

        assert_eq!(size_of::<PhysicalDeviceIdProperties>(), 64);
        assert_eq!(offset_of!(PhysicalDeviceIdProperties, device_luid), 48);
        assert_eq!(
            offset_of!(PhysicalDeviceIdProperties, device_luid_valid),
            60
        );
        assert_eq!(size_of::<PhysicalDeviceDriverProperties>(), 536);
        assert_eq!(offset_of!(PhysicalDeviceDriverProperties, driver_info), 276);
        assert_eq!(size_of::<PhysicalDevicePciBusInfo>(), 32);
        assert_eq!(offset_of!(PhysicalDevicePciBusInfo, pci_function), 28);

        assert_eq!(size_of::<PhysicalDeviceMemoryProperties>(), 520);
        assert_eq!(
            offset_of!(PhysicalDeviceMemoryProperties, memory_heap_count),
            260
        );
        assert_eq!(
            offset_of!(PhysicalDeviceMemoryProperties, memory_heaps),
            264
        );
        assert_eq!(size_of::<MemoryHeap>(), 16);
        assert_eq!(size_of::<PhysicalDeviceMemoryProperties2>(), 536);
        assert_eq!(size_of::<PhysicalDeviceMemoryBudgetProperties>(), 272);
        assert_eq!(
            offset_of!(PhysicalDeviceMemoryBudgetProperties, heap_usage),
            144
        );
        assert_eq!(size_of::<ExtensionProperties>(), 260);
    }

    #[test]
    fn the_allocation_structures_have_the_layout_of_the_header() {
        assert_eq!(size_of::<QueueFamilyProperties>(), 24);
        assert_eq!(size_of::<DeviceQueueCreateInfo>(), 40);
        assert_eq!(offset_of!(DeviceQueueCreateInfo, p_queue_priorities), 32);
        assert_eq!(size_of::<DeviceCreateInfo>(), 72);
        assert_eq!(offset_of!(DeviceCreateInfo, p_enabled_features), 64);
        assert_eq!(size_of::<MemoryAllocateInfo>(), 32);
        assert_eq!(offset_of!(MemoryAllocateInfo, memory_type_index), 24);
    }

    #[test]
    fn reading_this_machine_never_fails() {
        // On the development machine there is no loader, so this is the absent path; on a
        // machine with one it lists devices. Neither may panic or hang.
        match read() {
            Reading::Absent | Reading::Failed(_) => {}
            Reading::Listed(devices) => {
                for device in devices {
                    assert_ne!(device.api_version, "");
                }
            }
        }
    }
}
