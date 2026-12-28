// SPDX-License-Identifier: Apache-2.0
//! The only module of the crate that calls Windows directly (spec F02, D-F02-29).
//!
//! Every function here is a thin wrapper that returns safe Rust: an `Option`, a `Vec` or a plain
//! number. Nothing above this module sees a handle, a pointer or a union, and nothing here
//! decides anything.
//!
//! The workspace denies unsafe code; this module allows it because there is no other way to ask
//! the operating system for a graphics adapter's memory, a core's efficiency class or the
//! firmware's memory table. Every call below says why it is sound (F01, Q-F01-9).
// Calling the operating system means handing it pointers and widths of its own choosing. Each
// use below says why it is sound; these lints would otherwise fire on every one of them.
#![allow(
    clippy::borrow_as_ptr,
    clippy::cast_ptr_alignment,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap
)]
#![allow(unsafe_code)]

use ::windows::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemCodeIntegrityInformation,
};
use ::windows::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_PRESENT, HDEVINFO, SETUP_DI_REGISTRY_PROPERTY, SP_DEVINFO_DATA, SPDRP_ADDRESS,
    SPDRP_BUSNUMBER, SPDRP_DEVICEDESC, SPDRP_DRIVER, SPDRP_HARDWAREID,
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
    SetupDiGetDeviceRegistryPropertyW,
};
use ::windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE, HMODULE,
};
use ::windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG, DXGI_ADAPTER_FLAG_SOFTWARE,
    DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter1, IDXGIAdapter3,
    IDXGIFactory1,
};
use ::windows::Win32::Networking::NetworkListManager::{
    INetworkCostManager, INetworkListManager, NetworkListManager,
};
use ::windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
};
use ::windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use ::windows::Win32::System::Memory::{
    CreateMemoryResourceNotification, HighMemoryResourceNotification,
    LowMemoryResourceNotification, QueryMemoryResourceNotification,
};
use ::windows::Win32::System::Performance::{
    PDH_FMT, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_FMT_LARGE, PDH_HCOUNTER, PDH_HQUERY,
    PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use ::windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use ::windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_ROUTINE_FLAGS, RRF_RT_REG_DWORD,
    RRF_RT_REG_MULTI_SZ, RRF_RT_REG_QWORD, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW,
};
use ::windows::Win32::System::SystemInformation::GetTickCount64;
use ::windows::Win32::System::SystemInformation::{
    FIRMWARE_TABLE_PROVIDER, GetLogicalProcessorInformationEx, GetSystemDirectoryW,
    GetSystemFirmwareTable, GlobalMemoryStatusEx, MEMORYSTATUSEX, PROCESSOR_RELATIONSHIP,
    RelationProcessorCore, RelationProcessorPackage, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
};
use ::windows::Win32::System::Threading::{
    GetCurrentProcess, GetNumaHighestNodeNumber, IsProcessorFeaturePresent, IsWow64Process2,
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESSOR_FEATURE_ID,
    QueryFullProcessImageNameW,
};
use ::windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use ::windows::core::{Interface, PCWSTR, PWSTR};

use crate::os::windows_facts::{RegistryRead, Unreadable};

/// Milliseconds since the system started (spec F02, D-F02-54).
pub fn milliseconds_since_start() -> u64 {
    // SAFETY: the call takes nothing and returns a number.
    unsafe { GetTickCount64() }
}

/// The system folder, as Windows itself names it, whatever the environment says.
pub fn system_folder() -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut buffer = [0_u16; 260];
    // SAFETY: the call writes at most the length of the buffer it is given with it.
    let length = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    // Nothing, or the length that would have been needed.
    let written = buffer.get(..length).filter(|written| !written.is_empty())?;
    Some(std::ffi::OsString::from_wide(written).into())
}

/// The folder programs are installed in, as Windows itself names it, whatever the environment
/// says.
pub fn programs_folder() -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    // SAFETY: the identifier is a constant, and the answer is a string that is freed below.
    let name =
        unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None) }.ok()?;
    // SAFETY: the call succeeded, so `name` is a NUL-terminated string until it is freed.
    let folder = std::ffi::OsString::from_wide(unsafe { name.as_wide() });
    // SAFETY: the string is the caller's to free, once, and is not read again.
    unsafe { CoTaskMemFree(Some(name.as_ptr().cast())) };
    Some(folder.into())
}

/// The file version a program or library states in its version resource, as
/// `major.minor.build.revision` (spec F02, D-F02-56). `None`: it states none.
pub fn file_version(path: &std::path::Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let name = PCWSTR(wide.as_ptr());
    // SAFETY: `name` is NUL-terminated and outlives the call; no handle is asked for.
    let size = unsafe { GetFileVersionInfoSizeW(name, None) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0_u8; size as usize];
    // SAFETY: `data` holds the `size` bytes the previous call asked for, and lives past the call.
    unsafe { GetFileVersionInfoW(name, None, size, data.as_mut_ptr().cast()) }.ok()?;
    let mut fixed: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut length = 0_u32;
    let root: Vec<u16> = "\\".encode_utf16().chain(Some(0)).collect();
    // SAFETY: `data` is the version resource the system just wrote; the root block's answer is a
    // pointer into it, which is read below only while `data` lives, and only when it is as long
    // as the structure it points at.
    let found = unsafe {
        VerQueryValueW(
            data.as_ptr().cast(),
            PCWSTR(root.as_ptr()),
            &raw mut fixed,
            &raw mut length,
        )
    };
    if !found.as_bool()
        || fixed.is_null()
        || (length as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
    {
        return None;
    }
    // SAFETY: checked above: not null, and as long as the structure, inside `data`.
    let info = unsafe { std::ptr::read_unaligned(fixed.cast::<VS_FIXEDFILEINFO>()) };
    Some(format!(
        "{}.{}.{}.{}",
        info.dwFileVersionMS >> 16,
        info.dwFileVersionMS & 0xffff,
        info.dwFileVersionLS >> 16,
        info.dwFileVersionLS & 0xffff
    ))
}

/// The flag that marks one core as running more than one thread.
const LTP_PC_SMT: u8 = 0x1;
/// The firmware-table provider that carries the raw SMBIOS table.
const RAW_SMBIOS: u32 = u32::from_be_bytes(*b"RSMB");

/// One physical core, as the operating system describes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreInfo {
    /// Higher is faster. The operating system's own split, not a guess from a model string.
    pub efficiency_class: u8,
    /// Whether this core runs more than one thread.
    pub smt: bool,
    /// How many logical processors it carries.
    pub logical: u32,
}

/// One physical core per entry, or `None` when the interface refused.
pub fn processor_cores() -> Option<Vec<CoreInfo>> {
    let mut length: u32 = 0;
    // SAFETY: the documented way to ask for the buffer size: a null buffer with a length of
    // zero, which fails with "insufficient buffer" and writes the size it wants.
    let _ = unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, None, &mut length) };
    if length == 0 {
        return None;
    }
    // A `u64` buffer so the structures, which hold processor-group masks, are aligned.
    let mut buffer = vec![0u64; (length as usize).div_ceil(8) + 1];
    let bytes = u32::try_from(buffer.len() * 8).ok()?;
    let mut length = bytes;
    let start = buffer
        .as_mut_ptr()
        .cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>();
    // SAFETY: `start` points at `length` writable, aligned bytes that outlive the call.
    unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, Some(start), &mut length) }
        .ok()?;

    let mut cores = Vec::new();
    let mut offset = 0usize;
    let limit = length as usize;
    while offset + size_of::<u32>() * 2 <= limit {
        // SAFETY: `offset` stays inside the bytes the call wrote, and each entry says how long
        // it is in its own `Size` field, which is how the structure is documented to be walked.
        let entry = unsafe {
            &*buffer
                .as_ptr()
                .cast::<u8>()
                .add(offset)
                .cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>()
        };
        let size = entry.Size as usize;
        if size == 0 || offset + size > limit {
            break;
        }
        if entry.Relationship == RelationProcessorCore {
            // SAFETY: the union holds a processor relationship exactly when the entry says it is
            // one, which the line above checked.
            let processor: &PROCESSOR_RELATIONSHIP = unsafe { &entry.Anonymous.Processor };
            let logical = processor
                .GroupMask
                .iter()
                .take(processor.GroupCount as usize)
                .map(|group| group.Mask.count_ones())
                .sum::<u32>()
                .max(1);
            cores.push(CoreInfo {
                efficiency_class: processor.EfficiencyClass,
                smt: processor.Flags & LTP_PC_SMT != 0,
                logical,
            });
        }
        offset += size;
    }
    (!cores.is_empty()).then_some(cores)
}

/// The power state, as the operating system reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PowerStatus {
    /// Whether the machine is on mains power; `None` when the system says it does not know.
    pub ac_online: Option<bool>,
    /// Whether a battery is fitted.
    pub battery_present: bool,
    /// How full it is.
    pub battery_percent: Option<u32>,
    /// Whether a battery-saver mode is on.
    pub battery_saver: bool,
}

/// Reads the power state.
pub fn power_status() -> Option<PowerStatus> {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: the call fills a structure this frame owns.
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    Some(PowerStatus {
        ac_online: match status.ACLineStatus {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        },
        // Bit 7 of the battery flag means "no battery".
        battery_present: status.BatteryFlag & 0x80 == 0,
        battery_percent: (status.BatteryLifePercent <= 100)
            .then_some(u32::from(status.BatteryLifePercent)),
        battery_saver: status.SystemStatusFlag == 1,
    })
}

/// The raw firmware table that carries the memory and chassis descriptions.
///
/// It needs no administrator rights and costs about a millisecond, which is why the probe reads
/// it rather than a management query (spec F02, D-F02-17).
pub fn firmware_table() -> Option<Vec<u8>> {
    // SAFETY: asking for the size first, with no buffer, is how the call is documented.
    let provider = FIRMWARE_TABLE_PROVIDER(RAW_SMBIOS);
    let size = unsafe { GetSystemFirmwareTable(provider, 0, None) };
    if size == 0 {
        return None;
    }
    let mut buffer = vec![0u8; size as usize];
    // SAFETY: the buffer holds the number of bytes the call just asked for.
    let written = unsafe { GetSystemFirmwareTable(provider, 0, Some(&mut buffer)) };
    if written == 0 {
        return None;
    }
    buffer.truncate(written as usize);
    Some(buffer)
}

/// Whether this process runs under instruction translation (spec F02, D-F02-27).
pub fn translated() -> Option<bool> {
    let mut process_machine = ::windows::Win32::System::SystemInformation::IMAGE_FILE_MACHINE(0);
    let mut native_machine = ::windows::Win32::System::SystemInformation::IMAGE_FILE_MACHINE(0);
    // SAFETY: the pseudo-handle for the current process is always valid, and both outputs are
    // owned by this frame.
    unsafe {
        IsWow64Process2(
            GetCurrentProcess(),
            &mut process_machine,
            Some(&mut native_machine),
        )
    }
    .ok()?;
    // A process that is not translated reports an unknown process machine.
    Some(process_machine.0 != 0)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A string value of a registry key under the machine's hive.
pub fn registry_string(subkey: &str, name: &str) -> Option<String> {
    registry_string_in(HKEY_LOCAL_MACHINE, subkey, name)
}

/// A string value of a registry key under one hive.
fn registry_string_in(hive: HKEY, subkey: &str, name: &str) -> Option<String> {
    let subkey = wide(subkey);
    let name = wide(name);
    let mut size: u32 = 0;
    // SAFETY: a null data pointer asks for the size, which is how the call is documented.
    let status = unsafe {
        RegGetValueW(
            hive,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS || size == 0 {
        return None;
    }
    let mut buffer = vec![0u16; (size as usize).div_ceil(2) + 1];
    let mut size = u32::try_from(buffer.len() * 2).ok()?;
    // SAFETY: the buffer holds `size` writable bytes and outlives the call.
    let status = unsafe {
        RegGetValueW(
            hive,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let characters = (size as usize / 2).min(buffer.len());
    let text: String = String::from_utf16_lossy(&buffer[..characters]);
    crate::text::non_empty(&text)
}

/// A 32-bit number value of a registry key under the machine's hive.
pub fn registry_u32(subkey: &str, name: &str) -> Option<u32> {
    registry_number(subkey, name, RRF_RT_REG_DWORD).map(|value| value as u32)
}

/// A 64-bit number value of a registry key under the machine's hive.
pub fn registry_u64(subkey: &str, name: &str) -> Option<u64> {
    registry_number(subkey, name, RRF_RT_REG_QWORD)
}

fn registry_number(
    subkey: &str,
    name: &str,
    kind: ::windows::Win32::System::Registry::REG_ROUTINE_FLAGS,
) -> Option<u64> {
    let subkey = wide(subkey);
    let name = wide(name);
    let mut value: u64 = 0;
    let mut size: u32 = u32::try_from(size_of::<u64>()).ok()?;
    // SAFETY: the output is a local of exactly the size the call is told about.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(name.as_ptr()),
            kind,
            None,
            Some(std::ptr::from_mut(&mut value).cast()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then_some(value)
}

/// A value under the machine's hive, as raw bytes: `Ok(None)` when the key or the value is not
/// there, [`Unreadable`] when it is there and could not be read (spec F02, D-F02-78, D-F02-79).
fn registry_bytes(subkey: &str, name: &str, kind: REG_ROUTINE_FLAGS) -> RegistryRead<Vec<u8>> {
    let subkey = wide(subkey);
    let name = wide(name);
    let mut size: u32 = 0;
    // SAFETY: a null data pointer asks for the size, which is how the call is documented.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(name.as_ptr()),
            kind,
            None,
            None,
            Some(&mut size),
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if status != ERROR_SUCCESS {
        return Err(Unreadable);
    }
    // Room for a value that grew between the two calls, and for a terminator.
    let mut buffer = vec![0u8; size as usize + 8];
    let mut size = u32::try_from(buffer.len()).map_err(|_| Unreadable)?;
    // SAFETY: the buffer holds `size` writable bytes and outlives the call.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(name.as_ptr()),
            kind,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if status != ERROR_SUCCESS {
        return Err(Unreadable);
    }
    buffer.truncate((size as usize).min(buffer.len()));
    Ok(Some(buffer))
}

/// The UTF-16 characters of raw registry bytes.
fn utf16(bytes: &[u8]) -> Vec<u16> {
    let (pairs, _) = bytes.as_chunks::<2>();
    pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect()
}

/// A string value under the machine's hive; see [`registry_bytes`] for the two "no" answers.
pub fn registry_text(subkey: &str, name: &str) -> RegistryRead<String> {
    Ok(
        registry_bytes(subkey, name, RRF_RT_REG_SZ)?.and_then(|bytes| {
            let text = String::from_utf16_lossy(&utf16(&bytes));
            crate::text::non_empty(text.trim_end_matches('\0'))
        }),
    )
}

/// A list-of-strings value under the machine's hive, its empty strings left out.
pub fn registry_texts(subkey: &str, name: &str) -> RegistryRead<Vec<String>> {
    Ok(
        registry_bytes(subkey, name, RRF_RT_REG_MULTI_SZ)?.map(|bytes| {
            utf16(&bytes)
                .split(|unit| *unit == 0)
                .map(String::from_utf16_lossy)
                .filter(|text| !text.trim().is_empty())
                .collect()
        }),
    )
}

/// A 32- or 64-bit number value under the machine's hive.
pub fn registry_number_value(subkey: &str, name: &str) -> RegistryRead<u64> {
    // The two number types and nothing else: a binary value of the same length is not a number.
    let kind = REG_ROUTINE_FLAGS(RRF_RT_REG_DWORD.0 | RRF_RT_REG_QWORD.0);
    Ok(
        registry_bytes(subkey, name, kind)?.and_then(|bytes| match bytes.len() {
            4 => Some(u64::from(u32::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3],
            ]))),
            8 => Some(u64::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ])),
            _ => None,
        }),
    )
}

/// The structure the code-integrity query fills, as `winternl.h` declares it.
#[repr(C)]
struct CodeIntegrityInformation {
    length: u32,
    options: u32,
}

/// The system's code-integrity options (spec F02, D-F02-79): the documented query, which needs
/// no elevation. `None` when the system refused.
pub fn code_integrity_options() -> Option<u32> {
    let mut information = CodeIntegrityInformation {
        length: u32::try_from(size_of::<CodeIntegrityInformation>()).ok()?,
        options: 0,
    };
    let mut written: u32 = 0;
    // SAFETY: the structure is the one the query documents for this class, with its length set
    // as the query asks; it and `written` are owned by this frame and outlive the call.
    let status = unsafe {
        NtQuerySystemInformation(
            SystemCodeIntegrityInformation,
            std::ptr::from_mut(&mut information).cast(),
            information.length,
            &mut written,
        )
    };
    status.is_ok().then_some(information.options)
}

/// One adapter as the graphics interface describes it.
///
/// The 32-bit adapter-memory field of the management interface is deliberately absent: it is
/// wrong at and above 4 GiB (spec F02, D-F02-15).
#[derive(Debug, Clone, Default)]
pub struct DxgiAdapter {
    /// The adapter's description. Display only.
    pub description: String,
    /// Its PCI vendor identifier.
    pub vendor_id: u16,
    /// Its PCI device identifier.
    pub device_id: u16,
    /// Memory on the adapter itself.
    pub dedicated_video_bytes: u64,
    /// Main memory the adapter may address.
    pub shared_system_bytes: u64,
    /// Whether it is a renderer that runs on the processor.
    pub software: bool,
    /// The memory budget this process is given on it.
    pub budget_bytes: Option<u64>,
    /// How much of that budget this process is using.
    pub usage_bytes: Option<u64>,
    /// The adapter's locally unique id, as the cross-vendor loader also reports it.
    pub luid: [u8; 8],
    /// Whether an output (a display) is attached to it.
    pub has_output: bool,
}

/// Every adapter the graphics interface enumerates, in its own order.
pub fn dxgi_adapters() -> Option<Vec<DxgiAdapter>> {
    // SAFETY: the factory is a reference-counted interface released when it is dropped.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let mut adapters = Vec::new();
    for index in 0..64u32 {
        // SAFETY: enumeration past the last adapter returns an error rather than a bad pointer.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        // SAFETY: the description is returned by value; nothing of ours is handed over.
        let Ok(description) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        let name_length = description
            .Description
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(description.Description.len());
        let (budget_bytes, usage_bytes) = match adapter.cast::<IDXGIAdapter3>() {
            Ok(adapter) => {
                let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                // SAFETY: the structure is owned by this frame; the node index is zero because
                // the probe asks about the device as a whole.
                if unsafe {
                    adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
                }
                .is_ok()
                {
                    (Some(info.Budget), Some(info.CurrentUsage))
                } else {
                    (None, None)
                }
            }
            Err(_) => (None, None),
        };
        adapters.push(DxgiAdapter {
            description: String::from_utf16_lossy(&description.Description[..name_length]),
            vendor_id: u16::try_from(description.VendorId & 0xffff).unwrap_or(0),
            device_id: u16::try_from(description.DeviceId & 0xffff).unwrap_or(0),
            dedicated_video_bytes: description.DedicatedVideoMemory as u64,
            shared_system_bytes: description.SharedSystemMemory as u64,
            software: DXGI_ADAPTER_FLAG(description.Flags as i32) == DXGI_ADAPTER_FLAG_SOFTWARE,
            budget_bytes,
            usage_bytes,
            luid: luid_bytes(
                description.AdapterLuid.LowPart,
                description.AdapterLuid.HighPart,
            ),
            has_output: has_output(&adapter),
        });
    }
    Some(adapters)
}

/// A locally unique id as the eight bytes the cross-vendor loader reports for it: the low part,
/// then the high part, each in the machine's own byte order.
fn luid_bytes(low: u32, high: i32) -> [u8; 8] {
    let mut bytes = [0u8; 8];
    bytes[..4].copy_from_slice(&low.to_ne_bytes());
    bytes[4..].copy_from_slice(&high.to_ne_bytes());
    bytes
}

/// How many entries of one kind the logical-processor relationship lists: processor packages for
/// the socket count (spec F02, D-F02-45).
pub fn processor_packages() -> Option<u32> {
    let mut length: u32 = 0;
    // SAFETY: a null buffer with a length of zero asks for the size, as documented.
    let _ =
        unsafe { GetLogicalProcessorInformationEx(RelationProcessorPackage, None, &mut length) };
    if length == 0 {
        return None;
    }
    let mut buffer = vec![0u64; (length as usize).div_ceil(8) + 1];
    let mut length = u32::try_from(buffer.len() * 8).ok()?;
    let start = buffer
        .as_mut_ptr()
        .cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>();
    // SAFETY: `start` points at `length` writable, aligned bytes that outlive the call.
    unsafe { GetLogicalProcessorInformationEx(RelationProcessorPackage, Some(start), &mut length) }
        .ok()?;
    let mut packages = 0u32;
    let mut offset = 0usize;
    let limit = length as usize;
    while offset + size_of::<u32>() * 2 <= limit {
        // SAFETY: `offset` stays inside the bytes the call wrote; each entry says its own size.
        let entry = unsafe {
            &*buffer
                .as_ptr()
                .cast::<u8>()
                .add(offset)
                .cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>()
        };
        let size = entry.Size as usize;
        if size == 0 || offset + size > limit {
            break;
        }
        if entry.Relationship == RelationProcessorPackage {
            packages += 1;
        }
        offset += size;
    }
    (packages > 0).then_some(packages)
}

/// Whether the system's processor-feature query reports a feature present. A feature this Windows
/// does not know is reported absent too, so only a yes may be trusted (spec F02, D-F02-47).
pub fn processor_feature(id: u32) -> bool {
    // SAFETY: the call takes a number and returns a flag; an unknown number is simply "no".
    unsafe { IsProcessorFeaturePresent(PROCESSOR_FEATURE_ID(id)) }.as_bool()
}

/// The commit limit and the memory committed now, in bytes: what the system will back with main
/// memory and the page file together (spec F02, D-F02-52).
pub fn memory_commit() -> Option<(u64, u64)> {
    let mut status = MEMORYSTATUSEX {
        dwLength: u32::try_from(size_of::<MEMORYSTATUSEX>()).ok()?,
        ..MEMORYSTATUSEX::default()
    };
    // SAFETY: the structure is owned by this frame and its length field says how long it is.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    let limit = status.ullTotalPageFile;
    Some((limit, limit.saturating_sub(status.ullAvailPageFile)))
}

/// The system's two memory notifications, asked once: whether the low-memory one is signalled,
/// and whether the high-memory one is (spec F02, D-F02-61). `None` when either cannot be asked.
pub fn memory_notifications() -> Option<(bool, bool)> {
    let ask = |kind| -> Option<bool> {
        // SAFETY: the call takes a notification type and returns an owned handle, closed below.
        let handle = unsafe { CreateMemoryResourceNotification(kind) }.ok()?;
        let mut state = ::windows::core::BOOL(0);
        // SAFETY: the handle was opened above; the state is a local this frame owns.
        let asked = unsafe { QueryMemoryResourceNotification(handle, &mut state) }.is_ok();
        // SAFETY: the handle was opened above and is not used after this.
        let _ = unsafe { CloseHandle(handle) };
        asked.then_some(state.as_bool())
    };
    Some((
        ask(LowMemoryResourceNotification)?,
        ask(HighMemoryResourceNotification)?,
    ))
}

/// The two counters' instances, each a name and a value in bytes: dedicated, then shared.
pub type CounterReadings = (Vec<(String, u64)>, Vec<(String, u64)>);

/// A performance-data query, closed when dropped.
struct Query(PDH_HQUERY);

impl Drop for Query {
    fn drop(&mut self) {
        // SAFETY: the query was opened by `PdhOpenQueryW` and is closed once, here.
        let _ = unsafe { PdhCloseQuery(self.0) };
    }
}

/// The system's graphics performance counters, `GPU Process Memory(*)\Dedicated Usage` and
/// `…\Shared Usage`, read once: each instance's name and value in bytes (spec F02, D-F02-60).
/// `None` when the counters cannot be opened or read — a system without them, or a counter
/// service that does not answer.
pub fn gpu_process_memory() -> Option<CounterReadings> {
    let mut handle = PDH_HQUERY::default();
    // SAFETY: no data source (the live counters); the handle is written by the call.
    if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut handle) } != 0 {
        return None;
    }
    let query = Query(handle);
    let add = |path: &str| -> Option<PDH_HCOUNTER> {
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut counter = PDH_HCOUNTER::default();
        // SAFETY: the path is NUL-terminated and outlives the call; the counter is written by
        // it and belongs to the query, which frees it when closed.
        let status =
            unsafe { PdhAddEnglishCounterW(query.0, PCWSTR(wide.as_ptr()), 0, &mut counter) };
        (status == 0).then_some(counter)
    };
    let dedicated = add("\\GPU Process Memory(*)\\Dedicated Usage")?;
    let shared = add("\\GPU Process Memory(*)\\Shared Usage")?;
    // SAFETY: the query is open; one collection is enough for counters that are not rates.
    if unsafe { PdhCollectQueryData(query.0) } != 0 {
        return None;
    }
    Some((counter_values(dedicated)?, counter_values(shared)?))
}

// SAFETY: a query handle is the process's, not a thread's: the documented functions take it from
// any thread. `GpuCounters` owns its query and is used by one thread at a time (it is not `Sync`).
unsafe impl Send for Query {}

/// What one collection of the graphics counters a sampler reads gives (spec F02, D-F02-72):
/// each instance's name and its figure.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuCounterReadings {
    /// `GPU Engine(*)\Utilization Percentage`, in percent.
    pub engine: Vec<(String, f64)>,
    /// `GPU Adapter Memory(*)\Dedicated Usage`, in bytes.
    pub dedicated: Vec<(String, u64)>,
    /// `GPU Adapter Memory(*)\Shared Usage`, in bytes.
    pub shared: Vec<(String, u64)>,
}

/// The graphics counters a sampler reads every tick, one query kept open (spec F02, D-F02-72;
/// F18, D-F18-47): the engines' busy share — a rate, so the query is collected once when it is
/// opened and each reading is the share since the one before — and each adapter's memory in use.
pub struct GpuCounters {
    query: Query,
    engine: PDH_HCOUNTER,
    dedicated: PDH_HCOUNTER,
    shared: PDH_HCOUNTER,
}

// SAFETY: the counter handles belong to the query, which `GpuCounters` owns; see `Query`.
unsafe impl Send for GpuCounters {}

impl GpuCounters {
    /// Opens the query and takes its first collection. `None` when the counters cannot be opened.
    pub fn open() -> Option<Self> {
        let mut handle = PDH_HQUERY::default();
        // SAFETY: no data source (the live counters); the handle is written by the call.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut handle) } != 0 {
            return None;
        }
        let query = Query(handle);
        let add = |path: &str| -> Option<PDH_HCOUNTER> {
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let mut counter = PDH_HCOUNTER::default();
            // SAFETY: the path is NUL-terminated and outlives the call; the counter is written by
            // it and belongs to the query, which frees it when closed.
            let status =
                unsafe { PdhAddEnglishCounterW(query.0, PCWSTR(wide.as_ptr()), 0, &mut counter) };
            (status == 0).then_some(counter)
        };
        let engine = add("\\GPU Engine(*)\\Utilization Percentage")?;
        let dedicated = add("\\GPU Adapter Memory(*)\\Dedicated Usage")?;
        let shared = add("\\GPU Adapter Memory(*)\\Shared Usage")?;
        // SAFETY: the query is open. The first collection is the base a rate is taken from.
        if unsafe { PdhCollectQueryData(query.0) } != 0 {
            return None;
        }
        Some(Self {
            query,
            engine,
            dedicated,
            shared,
        })
    }

    /// Collects once more and reads the three counters. `None` when the collection fails; a
    /// counter whose instances cannot be formatted gives an empty list.
    pub fn read(&mut self) -> Option<GpuCounterReadings> {
        // SAFETY: the query is open, and owned by `self`.
        if unsafe { PdhCollectQueryData(self.query.0) } != 0 {
            return None;
        }
        Some(GpuCounterReadings {
            engine: counter_doubles(self.engine).unwrap_or_default(),
            dedicated: counter_values(self.dedicated).unwrap_or_default(),
            shared: counter_values(self.shared).unwrap_or_default(),
        })
    }
}

/// Every instance of one counter, formatted as a double.
fn counter_doubles(counter: PDH_HCOUNTER) -> Option<Vec<(String, f64)>> {
    formatted(counter, PDH_FMT_DOUBLE, |item| {
        // SAFETY: the value was asked for as a double.
        unsafe { item.FmtValue.Anonymous.doubleValue }
    })
}

/// Every instance of one counter, formatted as a 64-bit number.
fn counter_values(counter: PDH_HCOUNTER) -> Option<Vec<(String, u64)>> {
    formatted(counter, PDH_FMT_LARGE, |item| {
        // SAFETY: the value was asked for as a 64-bit number.
        u64::try_from(unsafe { item.FmtValue.Anonymous.largeValue }).unwrap_or(0)
    })
}

/// Every instance of one counter in `format`, each value read by `value`.
fn formatted<T>(
    counter: PDH_HCOUNTER,
    format: PDH_FMT,
    value: impl Fn(&PDH_FMT_COUNTERVALUE_ITEM_W) -> T,
) -> Option<Vec<(String, T)>> {
    let mut bytes: u32 = 0;
    let mut count: u32 = 0;
    // SAFETY: no buffer and a size of zero asks for the size, as documented.
    let status =
        unsafe { PdhGetFormattedCounterArrayW(counter, format, &mut bytes, &mut count, None) };
    if status != PDH_MORE_DATA {
        // No instance at all is an empty list, not a failure.
        return (status == 0).then(Vec::new);
    }
    // Room for the items and the names after them, aligned for the items.
    let words = (bytes as usize).div_ceil(size_of::<u64>()) + 1;
    let mut buffer = vec![0_u64; words];
    let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    // SAFETY: `buffer` holds at least `bytes` bytes, aligned for the items, which is what the
    // call is told.
    let status = unsafe {
        PdhGetFormattedCounterArrayW(counter, format, &mut bytes, &mut count, Some(items))
    };
    if status != 0 {
        return None;
    }
    let mut values = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        // SAFETY: the call wrote `count` items at the start of the buffer, which is alive.
        let item = unsafe { &*items.add(index) };
        if item.FmtValue.CStatus > 1 {
            // Neither valid nor new data: the instance gave no figure.
            continue;
        }
        // SAFETY: the name points into the same buffer, NUL-terminated by the call.
        let name = unsafe { item.szName.to_string() }.ok()?;
        values.push((name, value(item)));
    }
    Some(values)
}

/// The file name of a process's program, without its folder; `None` where the process has gone
/// or the system will not open it for a query (spec F02, D-F02-50).
pub fn process_image_name(pid: u32) -> Option<String> {
    // SAFETY: asking for the least access there is, which needs no privilege for most
    // processes; the handle is closed below on every path.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buffer = [0u16; 1024];
    let mut length = u32::try_from(buffer.len()).unwrap_or(0);
    // SAFETY: `buffer` holds `length` characters, which is what the call is told.
    let named = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .is_ok();
    // SAFETY: the handle was opened above and is not used after this.
    let _ = unsafe { CloseHandle(process) };
    if !named {
        return None;
    }
    let path = String::from_utf16_lossy(&buffer[..(length as usize).min(buffer.len())]);
    let name = path.rsplit(['\\', '/']).next().unwrap_or_default();
    crate::text::non_empty(name)
}

/// How many memory nodes the system presents: the highest node number plus one.
pub fn numa_nodes() -> Option<u32> {
    let mut highest = 0u32;
    // SAFETY: the output is a local this frame owns.
    unsafe { GetNumaHighestNodeNumber(&mut highest) }.ok()?;
    highest.checked_add(1)
}

/// The names of the subkeys of a key under the current user's hive.
pub fn user_subkeys(path: &str) -> Option<Vec<String>> {
    let path = wide(path);
    let mut key = HKEY::default();
    // SAFETY: the path is NUL-terminated; the handle is closed below on every path.
    let opened = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(path.as_ptr()),
            Some(0),
            KEY_READ,
            &mut key,
        )
    };
    if opened != ERROR_SUCCESS {
        return None;
    }
    let mut names = Vec::new();
    for index in 0..256u32 {
        let mut name = [0u16; 256];
        let mut length = u32::try_from(name.len()).unwrap_or(0);
        // SAFETY: `name` holds `length` characters, which is what the call is told.
        let status = unsafe {
            RegEnumKeyExW(
                key,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut length,
                None,
                None,
                None,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        names.push(String::from_utf16_lossy(
            &name[..(length as usize).min(name.len())],
        ));
    }
    // SAFETY: the handle was opened above and is not used after this.
    let _ = unsafe { RegCloseKey(key) };
    Some(names)
}

/// A string value of a key under the current user's hive.
pub fn user_string(subkey: &str, name: &str) -> Option<String> {
    registry_string_in(HKEY_CURRENT_USER, subkey, name)
}
/// One present device of a device class, as the device-setup interface describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetupDevice {
    /// Its description. Display only.
    pub description: Option<String>,
    /// Its first hardware identifier (`PCI\VEN_8086&DEV_7D1D&…`).
    pub hardware_id: Option<String>,
    /// Its driver's key under the class key (`{class}\0000`).
    pub driver_key: Option<String>,
    /// The bus number, for a device on a PCI bus.
    pub bus: Option<u32>,
    /// The device and function, packed, for a device on a PCI bus.
    pub address: Option<u32>,
}

/// The present devices of one device class (spec F02, D-F02-44, D-F02-45). Present only: a device
/// that was removed keeps its driver key, and must not be reported.
pub fn present_devices(class: &::windows::core::GUID) -> Option<Vec<SetupDevice>> {
    // SAFETY: the class GUID is a constant; the list is destroyed below on every path.
    let list =
        unsafe { SetupDiGetClassDevsW(Some(class), PCWSTR::null(), None, DIGCF_PRESENT) }.ok()?;
    let mut devices = Vec::new();
    for index in 0..256u32 {
        let mut data = SP_DEVINFO_DATA {
            cbSize: u32::try_from(size_of::<SP_DEVINFO_DATA>()).unwrap_or(0),
            ..SP_DEVINFO_DATA::default()
        };
        // SAFETY: `data` is a local with its size set, as the call requires; past the last
        // device the call fails rather than writing.
        if unsafe { SetupDiEnumDeviceInfo(list, index, &mut data) }.is_err() {
            break;
        }
        devices.push(SetupDevice {
            description: device_text(list, &data, SPDRP_DEVICEDESC),
            hardware_id: device_text(list, &data, SPDRP_HARDWAREID),
            driver_key: device_text(list, &data, SPDRP_DRIVER),
            bus: device_number(list, &data, SPDRP_BUSNUMBER),
            address: device_number(list, &data, SPDRP_ADDRESS),
        });
    }
    // SAFETY: the list was created above and is not used after this.
    let _ = unsafe { SetupDiDestroyDeviceInfoList(list) };
    Some(devices)
}

fn device_property(
    list: HDEVINFO,
    data: &SP_DEVINFO_DATA,
    property: SETUP_DI_REGISTRY_PROPERTY,
) -> Option<Vec<u8>> {
    let mut needed = 0u32;
    // SAFETY: a missing buffer asks for the size, as documented; the call fails and says it.
    let _ = unsafe {
        SetupDiGetDeviceRegistryPropertyW(list, data, property, None, None, Some(&mut needed))
    };
    if needed == 0 || needed > 64 * 1024 {
        return None;
    }
    let mut buffer = vec![0u8; needed as usize];
    // SAFETY: the buffer holds the number of bytes the call just asked for.
    unsafe {
        SetupDiGetDeviceRegistryPropertyW(list, data, property, None, Some(&mut buffer), None)
    }
    .ok()?;
    Some(buffer)
}

/// A text property: the first string of a string or a list of strings.
fn device_text(
    list: HDEVINFO,
    data: &SP_DEVINFO_DATA,
    property: SETUP_DI_REGISTRY_PROPERTY,
) -> Option<String> {
    let bytes = device_property(list, data, property)?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    crate::text::non_empty(&String::from_utf16_lossy(&units))
}

/// A 32-bit number property.
fn device_number(
    list: HDEVINFO,
    data: &SP_DEVINFO_DATA,
    property: SETUP_DI_REGISTRY_PROPERTY,
) -> Option<u32> {
    let bytes = device_property(list, data, property)?;
    Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))
}

/// What the network-list interface says about the machine's connectivity and its cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkState {
    /// The connectivity flags, for either IP version.
    pub connectivity: Option<u32>,
    /// The connection's cost flags.
    pub cost: Option<u32>,
}

/// Asks the network-list interface (spec F02, D-F02-45). Run it on a thread of its own: it
/// enters a multithreaded apartment and leaves it again, which must not touch a caller's.
pub fn network_state() -> Option<NetworkState> {
    // SAFETY: entering an apartment on this thread, left below on every path once entered.
    let entered = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if entered.is_err() {
        return None;
    }
    let state = (|| {
        // SAFETY: the class id is the interface's own; the object is released when dropped.
        let manager: INetworkListManager =
            unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL) }.ok()?;
        // SAFETY: a method of a live object, returning by value.
        let connectivity = unsafe { manager.GetConnectivity() }
            .ok()
            .and_then(|flags| u32::try_from(flags.0).ok());
        let cost = manager
            .cast::<INetworkCostManager>()
            .ok()
            .and_then(|costs| {
                let mut cost = 0u32;
                // SAFETY: the output is a local; no address asks about the machine as a whole.
                unsafe { costs.GetCost(&mut cost, std::ptr::null()) }.ok()?;
                Some(cost)
            });
        Some(NetworkState { connectivity, cost })
    })();
    // SAFETY: the apartment entered above, left once, on the same thread.
    unsafe { CoUninitialize() };
    state
}

/// Whether the graphics interface lists an output on an adapter, which is whether it drives a
/// display.
fn has_output(adapter: &IDXGIAdapter1) -> bool {
    // SAFETY: asking for the first output of a live adapter; none is an error, not a bad pointer.
    unsafe { adapter.EnumOutputs(0) }.is_ok()
}

/// Keeps the compiler honest about two imports the crate uses only through the calls above.
#[allow(dead_code)]
const fn unused(_: HANDLE, _: HMODULE) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_processor_describes_its_cores() {
        let cores = processor_cores().expect("Windows always answers this");
        assert_ne!(cores.len(), 0);
        assert!(cores.iter().map(|core| core.logical).sum::<u32>() >= cores.len() as u32);
    }

    #[test]
    fn the_power_state_is_readable() {
        let status = power_status().expect("Windows always answers this");
        if !status.battery_present {
            assert_eq!(status.ac_online, Some(true));
        }
    }

    #[test]
    fn the_firmware_table_is_readable_without_administrator_rights() {
        let table = firmware_table().expect("the firmware table is readable by any user");
        assert!(table.len() > 8);
    }

    #[test]
    fn the_registry_answers_for_a_key_that_exists_and_not_for_one_that_does_not() {
        let version = registry_string(
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "CurrentBuild",
        );
        assert!(version.is_some_and(|build| build.chars().all(|c| c.is_ascii_digit())));
        assert_eq!(registry_string(r"SOFTWARE\No\Such\Key", "Nothing"), None);
        assert_eq!(registry_u32(r"SOFTWARE\No\Such\Key", "Nothing"), None);
    }

    #[test]
    fn the_graphics_interface_enumerates_at_least_one_adapter() {
        let adapters = dxgi_adapters().expect("the graphics interface is always there");
        assert_ne!(adapters.len(), 0);
        assert!(
            adapters
                .iter()
                .all(|adapter| !adapter.description.is_empty())
        );
    }

    #[test]
    fn the_sockets_and_memory_nodes_are_answered() {
        assert!(processor_packages().is_some_and(|packages| packages >= 1));
        assert!(numa_nodes().is_some_and(|nodes| nodes >= 1));
    }

    #[test]
    fn the_device_setup_interface_lists_the_present_display_devices() {
        let displays = present_devices(
            &::windows::Win32::Devices::DeviceAndDriverInstallation::GUID_DEVCLASS_DISPLAY,
        )
        .expect("the display class can be listed");
        assert!(displays.iter().all(|device| device.hardware_id.is_some()));
    }

    #[test]
    fn the_network_list_answers_on_a_thread_of_its_own() {
        let state = std::thread::spawn(network_state).join().unwrap();
        assert!(state.is_some());
    }

    #[test]
    fn the_commit_limit_is_at_least_what_is_committed() {
        let (limit, used) = memory_commit().expect("Windows always answers this");
        assert!(limit > 0 && used <= limit, "{used} of {limit}");
    }

    #[test]
    fn this_process_is_named_by_its_program_file_and_never_by_a_path() {
        let name = process_image_name(std::process::id()).expect("a process may name itself");
        assert!(!name.contains('\\') && !name.contains('/'), "{name}");
        assert!(
            std::path::Path::new(&name)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("exe")),
            "{name}"
        );
    }

    #[test]
    fn translation_is_answered() {
        assert!(translated().is_some());
    }
}
