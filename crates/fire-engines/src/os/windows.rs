// SPDX-License-Identifier: Apache-2.0
//! Windows: the job object a process is created in, the creation itself, and the three things
//! asked of a process afterwards (spec F10, D-F10-11 and D-F10-20).
//!
//! **Why the process is created here and not by the standard library.** A child must be in
//! its job before it runs any code. The system offers that as an attribute of the creation
//! call; the standard library's process type cannot pass one on the stable toolchain. Creating
//! it suspended and assigning it afterwards would leave a moment in which Fire could be ended
//! and a suspended child would remain outside any job. So the creation call is made here,
//! with the job in its attribute list, and there is no such moment.
//!
//! The same attribute list names the only handles the child inherits — its input and its
//! output — so no other handle of Fire can reach it, the job's own least of all.
// Calling the operating system means handing it pointers and widths of its own choosing. Each
// use below says why it is sound; these lints would otherwise fire on every one of them.
#![allow(
    clippy::borrow_as_ptr,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap
)]
#![allow(unsafe_code)]

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::marker::PhantomData;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use windows::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows::Wdk::Storage::FileSystem::{
    FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_FOR_BACKUP_INTENT,
    FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, NTCREATEFILE_CREATE_OPTIONS,
    NtCreateFile,
};
use windows::Win32::Foundation::{
    DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER,
    ERROR_NO_MORE_FILES, ERROR_NONE_MAPPED, ERROR_SUCCESS, FILETIME, HANDLE, HLOCAL, LUID,
    LocalFree, NTSTATUS, OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError, STATUS_DELETE_PENDING,
    STATUS_FILE_IS_A_DIRECTORY, STATUS_NOT_A_DIRECTORY, STATUS_OBJECT_NAME_INVALID, UNICODE_STRING,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::NetworkManagement::NetManagement::{
    LG_INCLUDE_INDIRECT, LOCALGROUP_USERS_INFO_0, MAX_PREFERRED_LENGTH, NetApiBufferFree,
    NetUserGetLocalGroups,
};
use windows::Win32::Security::Authentication::Identity::{
    LSA_STRING, LSA_UNICODE_STRING, LsaConnectUntrusted, LsaDeregisterLogonProcess,
    LsaFreeReturnBuffer, LsaLogonUser, LsaLookupAuthenticationPackage, LsaNtStatusToWinError,
    MSV1_0_S4U_LOGON, MsV1_0S4ULogon, SECURITY_LOGON_TYPE,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    ConvertStringSidToSidW, SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows::Win32::Security::{
    ACL, AllocateLocallyUniqueId, DACL_SECURITY_INFORMATION, DuplicateTokenEx,
    GetKernelObjectSecurity, GetLengthSid, GetSecurityDescriptorDacl, GetTokenInformation,
    LookupAccountNameW, LookupAccountSidW, OBJECT_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, QUOTA_LIMITS,
    SID_AND_ATTRIBUTES, SID_NAME_USE, SecurityImpersonation, SetKernelObjectSecurity,
    SetTokenInformation, SidTypeUser, TOKEN_ACCESS_MASK, TOKEN_ADJUST_DEFAULT,
    TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TOKEN_SOURCE,
    TOKEN_USER, TokenIntegrityLevel, TokenPrimary, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ACCESS_RIGHTS, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_ID_INFO, FILE_NAME_NORMALIZED, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileFullDirectoryInfo,
    FileFullDirectoryRestartInfo, FileIdInfo, FileStandardInfo, GetFileInformationByHandleEx,
    GetFinalPathNameByHandleW, GetVolumeInformationByHandleW,
};
use windows::Win32::System::Console::{
    CTRL_BREAK_EVENT, CTRL_C_EVENT, GenerateConsoleCtrlEvent, GetConsoleCP, SetConsoleCtrlHandler,
};
use windows::Win32::System::IO::IO_STATUS_BLOCK;
use windows::Win32::System::JobObjects::{
    CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicAccountingInformation,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
    TerminateJobObject,
};
use windows::Win32::System::SystemInformation::{ComputerNameNetBIOS, GetComputerNameExW};
use windows::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW,
    CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
    GetExitCodeProcess, GetProcessTimes, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcessToken, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW,
    STARTUPINFOW, UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows::core::{PCWSTR, PSTR, PWSTR};

use std::net::{Ipv4Addr, TcpListener};
use std::os::windows::io::{AsRawSocket, FromRawSocket, OwnedSocket, RawSocket};
use std::path::PathBuf;

use fire_types::service::{ProcessStart, StartClock};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, IN_ADDR, IN_ADDR_0, IPPROTO_TCP, SO_EXCLUSIVEADDRUSE, SOCK_STREAM, SOCKADDR,
    SOCKADDR_IN, SOCKET, SOCKET_ERROR, SOL_SOCKET, WSA_FLAG_NO_HANDLE_INHERIT, WSA_FLAG_OVERLAPPED,
    WSADATA, WSAGetLastError, WSASocketW, WSAStartup, bind, listen, setsockopt,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{
    GetSystemTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
};

use super::{CounterNames, Counters, MachineTime, Recorded};
use crate::confine::{FolderLack, Lacking};

/// The exit code the system records for a process Fire ended. It is never reported: a process
/// ended by Fire has no code of its own (`ExitReport::code` is then absent). It is a value of
/// the range the system leaves to applications, which no program returns by habit, so that a
/// process which ended by itself in the instant before Fire ended it can be told apart.
pub(crate) const ENDED_BY_FIRE: u32 = 0xE0F1_0001;

/// The system's own code out of the binding's error, so that a refusal carries what the
/// system said and not a wrapping of it.
fn os_error(error: &windows::core::Error) -> io::Error {
    let result = error.code().0;
    // A result made from a system error code carries that code in its low sixteen bits.
    let code = if (result >> 16) & 0x1FFF == 7 {
        result & 0xFFFF
    } else {
        result
    };
    io::Error::from_raw_os_error(code)
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what)
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

// ── containment ──────────────────────────────────────────────────────────────

/// A job object that ends its members when its last handle closes, and from which a member
/// cannot break away. This value holds the only handle: it is not inheritable, it has no
/// name, and it is never duplicated. When it is dropped — or when Fire's process ends for any
/// reason, a kill included — the system closes it and ends every member.
#[derive(Debug)]
pub(crate) struct Containment {
    job: OwnedHandle,
}

impl Containment {
    pub(crate) fn new() -> io::Result<Self> {
        // SAFETY: no security attributes and no name are valid arguments; the call creates an
        // anonymous job that no other process can open by name, with a handle that is not
        // inheritable.
        let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(|e| os_error(&e))?;
        // SAFETY: the call succeeded, so `job` is a valid handle that nothing else owns;
        // `OwnedHandle` closes it exactly once.
        let job = unsafe { OwnedHandle::from_raw_handle(job.0) };

        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // Only this flag: without the two break-away flags, a member that asks to leave the
        // job is refused.
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `limits` is a live value of exactly the type this information class
        // documents, and the length passed is its size.
        unsafe {
            SetInformationJobObject(
                raw(&job),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(|e| os_error(&e))?;
        Ok(Self { job })
    }

    /// Ends every member, at once. Succeeds on a job that has none.
    pub(crate) fn end(&self) -> io::Result<()> {
        // SAFETY: the job handle is owned by `self` and valid for this call.
        unsafe { TerminateJobObject(raw(&self.job), ENDED_BY_FIRE) }.map_err(|e| os_error(&e))
    }

    /// How many processes the job holds now.
    pub(crate) fn members(&self) -> io::Result<u32> {
        let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: `accounting` is a live value of exactly the type this information class
        // documents, the length passed is its size, and no returned length is asked for.
        unsafe {
            QueryInformationJobObject(
                Some(raw(&self.job)),
                JobObjectBasicAccountingInformation,
                (&raw mut accounting).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                None,
            )
        }
        .map_err(|e| os_error(&e))?;
        Ok(accounting.ActiveProcesses)
    }
}

// ── creation ─────────────────────────────────────────────────────────────────

/// A process this module created, by the handle the system gave for it. While the handle is
/// held the system does not give the process's id to another process.
#[derive(Debug)]
pub(crate) struct Process {
    handle: OwnedHandle,
    id: u32,
    /// Whether the process shares Fire's console, so that a break event can reach it.
    console: bool,
}

/// One creation at a time. The two handles a child inherits must be inheritable while the
/// creation call runs; were two calls to run at once, each child could inherit the other's.
///
/// What this does not cover: a program started at the same instant by the standard library
/// elsewhere in Fire inherits every inheritable handle, these two copies included, for as
/// long as that program runs. Nothing is lost by it but time — the capture of this child's
/// output then ends with that other program — and it ends when every program Fire starts is
/// started here.
static CREATION: Mutex<()> = Mutex::new(());

/// Creates `program` inside `containment`, with exactly `arguments` and `environment`, in
/// `folder`, with no input and with both of its outputs going to `output`.
///
/// `low`: the process runs at low integrity, and `folder` is given its own access list and
/// labelled low first, so that it may write there and, by the system's rule that nothing
/// writes up, nowhere labelled higher (spec F10, D-F10-68, D-F10-86). A label or a token that
/// cannot be made is a refused creation: the program is never started at the level it was not
/// to run at. A folder that cannot be labelled is said as what it lacks ([`Lacking`],
/// D-F10-87).
///
/// `account`: the program runs as that local account, logged on without a password, on the
/// window station of its own logon session (spec F19, D-F19-68); a folder made low is then the
/// account's own. A logon that fails is a refused creation: the program never starts as Fire's
/// own account instead.
#[allow(clippy::too_many_arguments)]
pub(crate) fn create(
    containment: &Containment,
    program: &Path,
    arguments: &[String],
    environment: &[(String, String)],
    // The state root and, under it, the folder the program works in.
    (root, folder): (&Path, &Path),
    output: BorrowedHandle<'_>,
    low: bool,
    account: Option<&str>,
) -> io::Result<Process> {
    // The token the program runs with: the engines' account's, or a copy of Fire's own to make
    // low; none, Fire's own as it is.
    let token = match account {
        Some(name) => Some(logon(name)?),
        None if low => Some(own_primary()?),
        None => None,
    };
    if low && let Some(token) = &token {
        confine_folder(root, folder, &token_user(raw(token))?)?;
        lower(token)?;
    }
    let application = wide(program.as_os_str())?;
    let mut command_line = command_line(program, arguments)?;
    let block = environment_block(environment)?;
    let directory = wide(folder.as_os_str())?;
    // The system's empty device: a read from it ends at once, so the child has no input.
    let nothing = File::open("NUL")?;

    let _one_at_a_time = CREATION.lock().unwrap_or_else(PoisonError::into_inner);
    let input = inheritable(nothing.as_handle())?;
    let output = inheritable(output)?;
    let inherited = [raw(&input), raw(&output)];
    let jobs = [raw(&containment.job)];
    let mut attributes = Attributes::new(&inherited, &jobs)?;

    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = inherited[0];
    startup.StartupInfo.hStdOutput = inherited[1];
    startup.StartupInfo.hStdError = inherited[1];
    startup.lpAttributeList = attributes.list();
    // An empty name: the system connects a process of another account to the window station of
    // its own logon session, since it may not open Fire's (spec F19, D-F19-68).
    let mut own_station = [0_u16];
    if account.is_some() {
        startup.StartupInfo.lpDesktop = PWSTR(own_station.as_mut_ptr());
    }

    // SAFETY: the call takes no argument and reads only this process's console state.
    let console = unsafe { GetConsoleCP() } != 0;
    // A group of its own, so that a break event can be sent to it and to nothing else, and so
    // that an interrupt typed at Fire's console reaches Fire and not the child. Without a
    // console of Fire's to share, the child gets none of its own on the screen.
    let mut flags =
        EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_NEW_PROCESS_GROUP;
    if !console {
        flags |= CREATE_NO_WINDOW;
    }

    let mut created = PROCESS_INFORMATION::default();
    // SAFETY: every pointer is to a buffer that lives until the call returns. `application`,
    // `command_line`, `block` and `directory` end in a NUL (two for the block), and the
    // command line is writable, as the call requires. `startup` is the extended structure,
    // its size is in `cb`, and the flag that says so is set, so the system reads the
    // attribute list behind the plain structure the pointer is typed as. The attribute list
    // and the handles it points to outlive the call. Handles are inherited, and the
    // attribute list limits them to the two named. The token, where there is one, is a
    // primary token this process made from its own or was given by the logon, held open until
    // after the call. The desktop's name, where one is given, is an empty string that lives
    // until the call returns.
    unsafe {
        match &token {
            Some(token) => CreateProcessAsUserW(
                Some(raw(token)),
                PCWSTR(application.as_ptr()),
                Some(PWSTR(command_line.as_mut_ptr())),
                None,
                None,
                true,
                flags,
                Some(block.as_ptr().cast()),
                PCWSTR(directory.as_ptr()),
                (&raw const startup).cast::<STARTUPINFOW>(),
                &raw mut created,
            ),
            None => CreateProcessW(
                PCWSTR(application.as_ptr()),
                Some(PWSTR(command_line.as_mut_ptr())),
                None,
                None,
                true,
                flags,
                Some(block.as_ptr().cast()),
                PCWSTR(directory.as_ptr()),
                (&raw const startup).cast::<STARTUPINFOW>(),
                &raw mut created,
            ),
        }
    }
    .map_err(|e| os_error(&e))?;

    // SAFETY: the call succeeded, so both handles are valid and owned by nobody else; each is
    // wrapped once and closed once. The thread's handle is not needed: the process was not
    // created suspended.
    let (handle, thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(created.hProcess.0),
            OwnedHandle::from_raw_handle(created.hThread.0),
        )
    };
    drop(thread);
    Ok(Process {
        handle,
        id: created.dwProcessId,
        console,
    })
}

// ── low integrity, for a `run` step (spec F10, D-F10-68) ─────────────────────

/// What the system allocated for a conversion, released once, when this is dropped.
struct LocalMemory(*mut core::ffi::c_void);

impl Drop for LocalMemory {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer was allocated by the system for a conversion that documents
            // its release with this call, and it is released once, here.
            unsafe {
                LocalFree(Some(HLOCAL(self.0)));
            }
        }
    }
}

/// The integrity level "low", as the system writes its identifier.
const LOW_INTEGRITY: &str = crate::account::lists::LOW;

/// An identifier of a group that is the token's integrity level (the system's
/// `SE_GROUP_INTEGRITY`).
const GROUP_INTEGRITY: u32 = 0x20;

/// Readies a step's folder for a program at low integrity (spec F10, D-F10-86): gives it, and
/// what it already holds, the access list of a folder of `user`'s own — Fire's, or the engines'
/// account's (spec F19, D-F19-68) — then the low label, which refuses writing from below.
///
/// Setting a label needs the right to change the folder's owner (`WRITE_OWNER`), which a
/// folder on a second volume usually withholds from the account — there the account may only
/// modify. Its owner may always change its access list, and the launcher has just made the
/// folder, so the account owns it: the list [`own_list`](crate::confine::own_list) gives it
/// full control first, and the label can then be set on any volume that keeps access lists.
///
/// The folder is the one `folder` names under the state root `root`, reached and changed
/// through handles, never by its path a second time (spec F19, D-F19-77): at a system root
/// the folder is already the engines' account's when this runs, and whatever runs as that
/// account could put a junction where it was.
///
/// What stands in the way is said as what the folder lacks ([`Lacking`], D-F10-87), and
/// nothing is worked around: the program is then not started.
fn confine_folder(root: &Path, folder: &Path, user: &str) -> io::Result<()> {
    use crate::account::handles::Stage;

    let lacking =
        |lack: FolderLack, system: Option<i32>| io::Error::other(Lacking { lack, system });
    if keeps_access_lists(folder) == Some(false) {
        return Err(lacking(FolderLack::NoAccessLists, None));
    }
    crate::account::handles::confine(root, folder, user).map_err(|(stage, error)| {
        if error.raw_os_error() != Some(ERROR_ACCESS_DENIED.0 as i32) {
            return error;
        }
        match stage {
            Stage::List => lacking(FolderLack::ChangeAccess, error.raw_os_error()),
            Stage::Label => lacking(FolderLack::SetLabel, error.raw_os_error()),
        }
    })
}

/// Gives `folder` the access list of a folder of Fire's own ([`own_list`](crate::confine::own_list)),
/// passed on to what is already in it. Changing a folder's access list needs no privilege of
/// its owner. By its path: this is the state root of a person's own install as it is made
/// (spec F01, D-F01-36), which nobody else may change.
pub(crate) fn give_own_list(folder: &Path) -> io::Result<()> {
    let text = wide(OsStr::new(&crate::confine::own_list(&own_identifier()?)))?;
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: `text` ends in a NUL and lives until the call returns; `descriptor` is a live
    // place for the result, which the system allocates and `LocalMemory` releases.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(text.as_ptr()),
            SDDL_REVISION_1,
            &raw mut descriptor,
            None,
        )
    }
    .map_err(|e| os_error(&e))?;
    let _descriptor = LocalMemory(descriptor.0);
    let (mut present, mut defaulted) = (windows::core::BOOL(0), windows::core::BOOL(0));
    let mut list: *mut ACL = std::ptr::null_mut();
    // SAFETY: `descriptor` is the valid descriptor made above and outlives the call; the three
    // results are live places. The list the call points `list` at is inside the descriptor.
    unsafe {
        GetSecurityDescriptorDacl(
            descriptor,
            &raw mut present,
            &raw mut list,
            &raw mut defaulted,
        )
    }
    .map_err(|e| os_error(&e))?;
    if !present.as_bool() || list.is_null() {
        return Err(invalid("the description holds no list"));
    }
    let name = wide(folder.as_os_str())?;
    // SAFETY: `name` ends in a NUL; `list` points into the descriptor, which is released only
    // after this call. Only the access list is set, protected from what the folder above
    // passes on: the owner, the group and the label are left as they are.
    let set = unsafe {
        SetNamedSecurityInfoW(
            PCWSTR(name.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(list.cast_const()),
            None,
        )
    };
    if set != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(set.0 as i32));
    }
    Ok(())
}

/// The identifier of the account this process runs as, as the system writes it.
pub(crate) fn own_identifier() -> io::Result<String> {
    let mut own = HANDLE::default();
    // SAFETY: this process's pseudo-handle needs no closing; `own` is a live place for the
    // result.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut own) }
        .map_err(|e| os_error(&e))?;
    // SAFETY: the call succeeded, so `own` is a new, valid handle that nothing else owns.
    let own = unsafe { OwnedHandle::from_raw_handle(own.0) };
    token_user(raw(&own))
}

/// The accounts that own a socket listening on `port` on the loopback address or on every
/// address (spec F10, D-F10-130): for each such listener in the system's TCP tables, the process
/// the table says owns it, and the user of that process's token. A process whose token this
/// process may not read is an error: an owner that cannot be read is no owner.
pub(crate) fn listener_owners(port: u16) -> io::Result<Vec<String>> {
    let mut pids = Vec::new();
    for family in [AF_INET, AF_INET6] {
        let table = tcp_listeners(u32::from(family.0))?;
        if family == AF_INET {
            // SAFETY: the system wrote a `MIB_TCPTABLE_OWNER_PID` at the start of the buffer,
            // aligned, with as many rows after its count as the count says.
            let rows = unsafe {
                let head = table.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
                std::slice::from_raw_parts(
                    (&raw const (*head).table).cast::<MIB_TCPROW_OWNER_PID>(),
                    (*head).dwNumEntries as usize,
                )
            };
            for row in rows {
                let address = Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes());
                if local_port(row.dwLocalPort) == port
                    && (address.is_loopback() || address.is_unspecified())
                {
                    pids.push(row.dwOwningPid);
                }
            }
        } else {
            // SAFETY: as above, for a `MIB_TCP6TABLE_OWNER_PID`.
            let rows = unsafe {
                let head = table.as_ptr().cast::<MIB_TCP6TABLE_OWNER_PID>();
                std::slice::from_raw_parts(
                    (&raw const (*head).table).cast::<MIB_TCP6ROW_OWNER_PID>(),
                    (*head).dwNumEntries as usize,
                )
            };
            for row in rows {
                let address = std::net::Ipv6Addr::from(row.ucLocalAddr);
                let reaches = address.is_loopback()
                    || address.is_unspecified()
                    || address
                        .to_ipv4_mapped()
                        .is_some_and(|mapped| mapped.is_loopback() || mapped.is_unspecified());
                if local_port(row.dwLocalPort) == port && reaches {
                    pids.push(row.dwOwningPid);
                }
            }
        }
    }
    pids.sort_unstable();
    pids.dedup();
    pids.into_iter().map(process_user).collect()
}

/// A port as the TCP table writes it: in the low half of the word, in network order.
fn local_port(word: u32) -> u16 {
    u16::from_be(u16::try_from(word & 0xFFFF).unwrap_or(0))
}

/// The listeners of one address family, as the system's TCP table with each owner's process,
/// in a buffer of whole machine words, so that the table at its start is aligned.
fn tcp_listeners(family: u32) -> io::Result<Vec<usize>> {
    let mut bytes = 0_u32;
    loop {
        let mut buffer = vec![0_usize; (bytes as usize).div_ceil(size_of::<usize>()).max(1)];
        let mut asked = u32::try_from(buffer.len() * size_of::<usize>()).unwrap_or(u32::MAX);
        // SAFETY: `buffer` is `asked` bytes long and lives through the call; `asked` is a live
        // place for the size the system wants when the buffer is too small.
        let answer = unsafe {
            GetExtendedTcpTable(
                Some(buffer.as_mut_ptr().cast()),
                &raw mut asked,
                false,
                family,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if answer == ERROR_SUCCESS.0 {
            return Ok(buffer);
        }
        if answer != ERROR_INSUFFICIENT_BUFFER.0 || asked <= bytes {
            return Err(io::Error::from_raw_os_error(answer as i32));
        }
        bytes = asked;
    }
}

/// The identifier of the account process `pid` runs as, from its token.
fn process_user(pid: u32) -> io::Result<String> {
    // SAFETY: a query of a process by its number; the handle returned is new and owned below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map_err(|e| os_error(&e))?;
    // SAFETY: the call succeeded, so `process` is a new, valid handle that nothing else owns.
    let process = unsafe { OwnedHandle::from_raw_handle(process.0) };
    let mut token = HANDLE::default();
    // SAFETY: `process` is valid and may be queried; `token` is a live place for the result.
    unsafe { OpenProcessToken(raw(&process), TOKEN_QUERY, &raw mut token) }
        .map_err(|e| os_error(&e))?;
    // SAFETY: the call succeeded, so `token` is a new, valid handle that nothing else owns.
    let token = unsafe { OwnedHandle::from_raw_handle(token.0) };
    token_user(raw(&token))
}

/// The identifier of the account `token` is of, as the system writes it. `token` must be a
/// valid handle that may be queried.
fn token_user(token: HANDLE) -> io::Result<String> {
    let mut bytes = 0_u32;
    // SAFETY: the documented way to ask for the size: no buffer, which fails with "insufficient
    // buffer" and writes the size it wants into `bytes`.
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &raw mut bytes) };
    if bytes == 0 {
        return Err(io::Error::last_os_error());
    }
    // Whole machine words, so that the structure at its start is aligned.
    let mut buffer = vec![0_usize; (bytes as usize).div_ceil(size_of::<usize>())];
    // SAFETY: `buffer` is at least `bytes` long and lives until the identifier made from it
    // below is converted; `bytes` is a live place for the length used.
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            bytes,
            &raw mut bytes,
        )
    }
    .map_err(|e| os_error(&e))?;
    // SAFETY: the call filled the buffer with a `TOKEN_USER`, which begins it, aligned; the
    // identifier it points to is inside the same buffer, which outlives this borrow.
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    sid_text(user.User.Sid)
}

/// An identifier as the system writes it. `sid` must point to a valid identifier.
fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = PWSTR::null();
    // SAFETY: the caller hands a valid identifier; `text` is a live place for the result, which
    // the system allocates and `LocalMemory` releases.
    unsafe { ConvertSidToStringSidW(sid, &raw mut text) }.map_err(|e| os_error(&e))?;
    let _text = LocalMemory(text.0.cast());
    // SAFETY: the conversion succeeded, so `text` is a NUL-ended string the system made.
    unsafe { text.to_string() }.map_err(|_| invalid("the account's identifier is not text"))
}

/// The flag of a volume that keeps access lists (the system's `FILE_PERSISTENT_ACLS`).
const PERSISTENT_ACLS: u32 = 0x8;

/// Whether the volume `folder` is on keeps access lists. `None`: the system would not say.
pub(crate) fn keeps_access_lists(folder: &Path) -> Option<bool> {
    use std::os::windows::fs::OpenOptionsExt;
    // Asking for no access: only the handle is wanted. A folder opens only with this flag.
    let opened = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(folder)
        .ok()?;
    let mut flags = 0_u32;
    // SAFETY: the handle is the open file's, valid for the call; only the flags are asked for,
    // into a live place.
    unsafe {
        GetVolumeInformationByHandleW(
            HANDLE(opened.as_raw_handle()),
            None,
            None,
            None,
            Some(&raw mut flags),
            None,
        )
    }
    .ok()?;
    Some(flags & PERSISTENT_ACLS != 0)
}

/// A primary token made from this process's own, with the same account and groups: what a `run`
/// step is created with once [`lower`] made it low.
fn own_primary() -> io::Result<OwnedHandle> {
    let mut own = HANDLE::default();
    // SAFETY: this process's pseudo-handle needs no closing; `own` is a live place for the
    // result.
    unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ASSIGN_PRIMARY,
            &raw mut own,
        )
    }
    .map_err(|e| os_error(&e))?;
    // SAFETY: the call succeeded, so `own` is a new, valid handle that nothing else owns.
    let own = unsafe { OwnedHandle::from_raw_handle(own.0) };
    let mut copy = HANDLE::default();
    // SAFETY: `own` is valid for the call; nought asks for the same access as it has; `copy`
    // is a live place for the result.
    unsafe {
        DuplicateTokenEx(
            raw(&own),
            TOKEN_ACCESS_MASK(0),
            None,
            SecurityImpersonation,
            TokenPrimary,
            &raw mut copy,
        )
    }
    .map_err(|e| os_error(&e))?;
    // SAFETY: the call succeeded, so `copy` is a new, valid handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(copy.0) })
}

/// Makes `token`'s integrity low, which needs no privilege: what a `run` step is created with
/// (spec F10, D-F10-68). Its account and groups stay; only the level is lower.
fn lower(token: &OwnedHandle) -> io::Result<()> {
    let text = wide(OsStr::new(LOW_INTEGRITY))?;
    let mut sid = PSID::default();
    // SAFETY: `text` ends in a NUL; `sid` is a live place for the result, which the system
    // allocates and `LocalMemory` releases.
    unsafe { ConvertStringSidToSidW(PCWSTR(text.as_ptr()), &raw mut sid) }
        .map_err(|e| os_error(&e))?;
    let _sid = LocalMemory(sid.0);
    let label = TOKEN_MANDATORY_LABEL {
        Label: SID_AND_ATTRIBUTES {
            Sid: sid,
            Attributes: GROUP_INTEGRITY,
        },
    };
    // SAFETY: `sid` is the valid identifier made above.
    let size = size_of::<TOKEN_MANDATORY_LABEL>() as u32 + unsafe { GetLengthSid(sid) };
    // SAFETY: `token` is a valid primary token this process made or was given, with the right
    // to adjust it; `label` and the identifier it points to live until the call returns, and
    // `size` covers both, as the call documents.
    unsafe {
        SetTokenInformation(
            raw(token),
            TokenIntegrityLevel,
            (&raw const label).cast(),
            size,
        )
    }
    .map_err(|e| os_error(&e))
}

/// A copy of `handle` that a child may inherit. The original stays as it was.
fn inheritable(handle: BorrowedHandle<'_>) -> io::Result<OwnedHandle> {
    let mut copy = HANDLE::default();
    // SAFETY: `handle` is borrowed, so it is valid for the call; source and target are this
    // process, whose pseudo-handle needs no closing; `copy` is a live place for the result.
    unsafe {
        let this = GetCurrentProcess();
        DuplicateHandle(
            this,
            HANDLE(handle.as_raw_handle()),
            this,
            &raw mut copy,
            0,
            true,
            DUPLICATE_SAME_ACCESS,
        )
    }
    .map_err(|e| os_error(&e))?;
    // SAFETY: the call succeeded, so `copy` is a new, valid handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(copy.0) })
}

/// The attribute list of one creation: the handles the child inherits and the job it is in.
/// The values it points to are borrowed for as long as it lives.
struct Attributes<'values> {
    /// The system's opaque list. Whole machine words, so that it is aligned for anything the
    /// system keeps in it.
    buffer: Vec<usize>,
    _values: PhantomData<&'values [HANDLE]>,
}

impl<'values> Attributes<'values> {
    fn new(inherited: &'values [HANDLE], jobs: &'values [HANDLE]) -> io::Result<Self> {
        const COUNT: u32 = 2;
        let mut bytes = 0_usize;
        // SAFETY: the documented way to ask for the size: no list, which fails with
        // "insufficient buffer" and writes the size it wants into `bytes`.
        let _ = unsafe { InitializeProcThreadAttributeList(None, COUNT, None, &raw mut bytes) };
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buffer = vec![0_usize; bytes.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(buffer.as_mut_ptr().cast());
        // SAFETY: `buffer` is at least `bytes` long, aligned for a machine word, and is not
        // moved or freed while the list is in use: the vector's storage stays where it is
        // when the vector itself moves into `Self`.
        unsafe { InitializeProcThreadAttributeList(Some(list), COUNT, None, &raw mut bytes) }
            .map_err(|e| os_error(&e))?;
        // From here the list is initialised, and dropping `attributes` deletes it.
        let attributes = Self {
            buffer,
            _values: PhantomData,
        };
        for (attribute, values) in [
            (PROC_THREAD_ATTRIBUTE_HANDLE_LIST, inherited),
            (PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs),
        ] {
            // SAFETY: the list is initialised with room for two attributes. `values` is an
            // array of handles, which is what both attributes take, the length is its size in
            // bytes, and the lifetime on `Self` keeps it alive as long as the list.
            unsafe {
                UpdateProcThreadAttribute(
                    list,
                    0,
                    attribute as usize,
                    Some(values.as_ptr().cast()),
                    size_of_val(values),
                    None,
                    None,
                )
            }
            .map_err(|e| os_error(&e))?;
        }
        Ok(attributes)
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        LPPROC_THREAD_ATTRIBUTE_LIST(self.buffer.as_mut_ptr().cast())
    }
}

impl Drop for Attributes<'_> {
    fn drop(&mut self) {
        // SAFETY: a value of this type exists only after the list was initialised, and the
        // list is deleted here once.
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

// ── the engines' account (spec F19, D-F19-66 … D-F19-68) ─────────────────────
//
// Of the account itself only the look-up runs on the build machine, and it reads: the account
// exists only where `fire install --scope system` made it, and its logon is the service's; both
// wait for a Windows test machine. What its access lists are made with — an entry held by its own
// handle, below — is tried there on folders of a test's own.

/// The computer's own name, the domain of its local accounts (its `NetBIOS` name).
fn computer_name() -> io::Result<String> {
    let mut size = 0_u32;
    // SAFETY: the documented way to ask for the size: no buffer, which fails with "more data"
    // and writes the size wanted, its end included, into `size`.
    let _ = unsafe { GetComputerNameExW(ComputerNameNetBIOS, None, &raw mut size) };
    if size == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0_u16; size as usize];
    // SAFETY: `buffer` holds `size` units and lives until the call returns; `size` is a live
    // place for the length written, without the end.
    unsafe {
        GetComputerNameExW(
            ComputerNameNetBIOS,
            Some(PWSTR(buffer.as_mut_ptr())),
            &raw mut size,
        )
    }
    .map_err(|e| os_error(&e))?;
    buffer.truncate(size as usize);
    String::from_utf16(&buffer).map_err(|_| invalid("the computer's name is not text"))
}

/// The identifier of the computer's own user `name`, as the system writes it (D-F19-66): looked
/// up as `<computer>\<name>`, so that an account of a domain is never taken. `None`: the
/// computer has no user of that name.
pub(crate) fn account_sid(name: &str) -> io::Result<Option<String>> {
    let qualified = wide(OsStr::new(&format!("{}\\{name}", computer_name()?)))?;
    let (mut sid_bytes, mut domain_units) = (0_u32, 0_u32);
    let mut kind = SID_NAME_USE::default();
    // SAFETY: the documented way to ask for the sizes: no buffers, which fails with
    // "insufficient buffer" and writes both sizes; `qualified` ends in a NUL and lives until
    // the call returns; the three results are live places.
    let sized = unsafe {
        LookupAccountNameW(
            PCWSTR::null(),
            PCWSTR(qualified.as_ptr()),
            None,
            &raw mut sid_bytes,
            None,
            &raw mut domain_units,
            &raw mut kind,
        )
    };
    if let Err(error) = sized {
        let error = os_error(&error);
        match error.raw_os_error() {
            Some(code) if code == ERROR_NONE_MAPPED.0 as i32 => return Ok(None),
            Some(code) if code == ERROR_INSUFFICIENT_BUFFER.0 as i32 => {}
            _ => return Err(error),
        }
    }
    // Whole machine words, so that the identifier is aligned.
    let mut sid = vec![0_usize; (sid_bytes as usize).div_ceil(size_of::<usize>())];
    let mut domain = vec![0_u16; domain_units as usize];
    // SAFETY: both buffers are at least the sizes the first call asked for and live until the
    // identifier is converted below; `qualified` ends in a NUL; the results are live places.
    unsafe {
        LookupAccountNameW(
            PCWSTR::null(),
            PCWSTR(qualified.as_ptr()),
            Some(PSID(sid.as_mut_ptr().cast())),
            &raw mut sid_bytes,
            Some(PWSTR(domain.as_mut_ptr())),
            &raw mut domain_units,
            &raw mut kind,
        )
    }
    .map_err(|e| os_error(&e))?;
    if kind != SidTypeUser {
        return Ok(None);
    }
    sid_text(PSID(sid.as_mut_ptr().cast())).map(Some)
}

/// Whether the computer's own user `name` is a member of the Administrators group, directly or
/// through another of the computer's groups (spec F19, D-F19-73). The group is found by its
/// identifier, since its name is in the system's language.
pub(crate) fn administrator(name: &str) -> io::Result<bool> {
    /// What the network interface allocated, released once, when this is dropped.
    struct NetBuffer(*mut u8);
    impl Drop for NetBuffer {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: the buffer was allocated by the interface for this call, which
                // documents its release with this one; it is released once, here.
                unsafe {
                    NetApiBufferFree(Some(self.0.cast_const().cast()));
                }
            }
        }
    }

    let group = administrators_name()?;
    let user = wide(OsStr::new(name))?;
    let mut buffer: *mut u8 = std::ptr::null_mut();
    let (mut read, mut total) = (0_u32, 0_u32);
    // SAFETY: `user` ends in a NUL; `buffer`, `read` and `total` are live places; the buffer the
    // system allocates is released by `NetBuffer`.
    let code = unsafe {
        NetUserGetLocalGroups(
            PCWSTR::null(),
            PCWSTR(user.as_ptr()),
            0,
            LG_INCLUDE_INDIRECT,
            &raw mut buffer,
            MAX_PREFERRED_LENGTH,
            &raw mut read,
            &raw mut total,
        )
    };
    let buffer = NetBuffer(buffer);
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    if buffer.0.is_null() {
        return Ok(false);
    }
    // SAFETY: at level 0 the buffer is an array of `read` entries, aligned, alive while
    // `buffer` is.
    // The system allocates the buffer aligned for its entries; the binding types it as bytes.
    #[allow(clippy::cast_ptr_alignment)]
    let entries = unsafe {
        std::slice::from_raw_parts(
            buffer.0.cast::<LOCALGROUP_USERS_INFO_0>().cast_const(),
            read as usize,
        )
    };
    Ok(entries.iter().any(|entry| {
        // SAFETY: each name is a NUL-ended string inside the buffer, which lives.
        unsafe { entry.lgrui0_name.to_string() }.is_ok_and(|name| name == group)
    }))
}

/// The Administrators group's name on this computer, in its language.
fn administrators_name() -> io::Result<String> {
    let sid = Sid::from_text(ADMINISTRATORS)?;
    let (mut name_units, mut domain_units) = (0_u32, 0_u32);
    let mut kind = SID_NAME_USE::default();
    // SAFETY: the documented way to ask for the sizes: no buffers, which fails with
    // "insufficient buffer" and writes both; the identifier is valid; the results are live.
    let _ = unsafe {
        LookupAccountSidW(
            PCWSTR::null(),
            sid.get(),
            None,
            &raw mut name_units,
            None,
            &raw mut domain_units,
            &raw mut kind,
        )
    };
    if name_units == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut name = vec![0_u16; name_units as usize];
    let mut domain = vec![0_u16; domain_units.max(1) as usize];
    // SAFETY: both buffers hold the sizes the first call asked for and live until the call
    // returns; the identifier is valid; the results are live places.
    unsafe {
        LookupAccountSidW(
            PCWSTR::null(),
            sid.get(),
            Some(PWSTR(name.as_mut_ptr())),
            &raw mut name_units,
            Some(PWSTR(domain.as_mut_ptr())),
            &raw mut domain_units,
            &raw mut kind,
        )
    }
    .map_err(|e| os_error(&e))?;
    name.truncate(name_units as usize);
    String::from_utf16(&name).map_err(|_| invalid("the group's name is not text"))
}

/// An identifier made from its text, released once, when this is dropped.
struct Sid(LocalMemory);

impl Sid {
    fn from_text(text: &str) -> io::Result<Self> {
        let text = wide(OsStr::new(text))?;
        let mut sid = PSID::default();
        // SAFETY: `text` ends in a NUL; `sid` is a live place for the result, which the system
        // allocates and `LocalMemory` releases.
        unsafe { ConvertStringSidToSidW(PCWSTR(text.as_ptr()), &raw mut sid) }
            .map_err(|e| os_error(&e))?;
        Ok(Self(LocalMemory(sid.0)))
    }

    fn get(&self) -> PSID {
        PSID(self.0.0)
    }
}

/// The Administrators group, found by its identifier, since its name is in the system's
/// language.
const ADMINISTRATORS: &str = crate::account::lists::ADMINISTRATORS;

// ── an entry held by its own handle (spec F19, D-F19-77) ─────────────────────
//
// What the acts on the engines' account's folders are made of: an entry is opened as itself,
// from the handle of the folder that holds it; what it is and its security are read through
// its handle, and its security is set through the same handle, for that one entry — the
// system passes nothing on to what is below it. What is opened, in which order, and what is
// written is decided in `account::handles`; nothing here decides anything.

/// What a folder is opened for beside what its caller asks: to be listed and passed through
/// (`FILE_LIST_DIRECTORY`, `FILE_TRAVERSE`).
const FOLDER_ACCESS: u32 = 0x0000_0021;
/// To wait on a handle (`SYNCHRONIZE`), which a handle that is read in order needs.
const SYNCHRONIZE: u32 = 0x0010_0000;

/// Opens the folder at `path` as itself, by its path: a link or a junction there is opened,
/// not followed. Shared with everybody for everything: what is read and changed is the
/// handle's.
pub(crate) fn open_as_itself(path: &Path, access: u32) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    std::fs::OpenOptions::new()
        .access_mode(access | FOLDER_ACCESS | SYNCHRONIZE)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
}

/// One open from the handle `from`, of the name `name` — which the caller has checked is one
/// name, or none — as itself. The system's own status when it refuses.
fn open_from(
    from: &File,
    name: &mut [u16],
    access: u32,
    kind: NTCREATEFILE_CREATE_OPTIONS,
) -> Result<File, NTSTATUS> {
    let Ok(bytes) = u16::try_from(name.len() * 2) else {
        return Err(STATUS_OBJECT_NAME_INVALID);
    };
    let name = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: PWSTR(name.as_mut_ptr()),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: HANDLE(from.as_raw_handle()),
        ObjectName: &raw const name,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: std::ptr::null(),
        SecurityQualityOfService: std::ptr::null(),
    };
    let mut handle = HANDLE::default();
    let mut said = IO_STATUS_BLOCK::default();
    // SAFETY: `attributes` and the name it points at live until the call returns, and the
    // name's length is that of the units it points at; `from` is a live handle, borrowed for
    // the call; `handle` and `said` are live places for the results. Nothing is created: the
    // disposition opens what is there, as itself and never through a link.
    let status = unsafe {
        NtCreateFile(
            &raw mut handle,
            FILE_ACCESS_RIGHTS(access | SYNCHRONIZE),
            &raw const attributes,
            &raw mut said,
            None,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            kind | FILE_OPEN_REPARSE_POINT
                | FILE_OPEN_FOR_BACKUP_INTENT
                | FILE_SYNCHRONOUS_IO_NONALERT,
            None,
            0,
        )
    };
    if status.0 < 0 {
        return Err(status);
    }
    // SAFETY: the call succeeded, so `handle` is a new, valid handle that nothing else owns.
    Ok(unsafe { File::from_raw_handle(handle.0) })
}

/// The system's status as an error. An entry that is being removed is one that is not there.
fn status_error(status: NTSTATUS) -> io::Error {
    if status == STATUS_DELETE_PENDING {
        return io::Error::from(io::ErrorKind::NotFound);
    }
    // SAFETY: a plain conversion of a value.
    let code = unsafe { RtlNtStatusToDosError(status) };
    io::Error::from_raw_os_error(code as i32)
}

/// Opens `name` in the folder `folder` holds, as itself and by that one name: the system looks
/// the name up in the folder the handle is of, wherever a path to it may lead by now, and a
/// link or a junction of that name is opened, not followed. A folder is opened to be listed
/// too; a file with no access to what it holds, so that no other program's open of it stands in
/// the way. `folder_first`: what the entry is tried as first — it is opened as what it is
/// either way.
pub(crate) fn open_in(
    folder: &File,
    name: &OsStr,
    access: u32,
    folder_first: bool,
) -> io::Result<File> {
    const SEPARATORS: [u16; 4] = [b'\\' as u16, b'/' as u16, b':' as u16, 0];
    let mut units: Vec<u16> = name.encode_wide().collect();
    // One name: with a separator in it the system would walk a way, following what is on it,
    // and with a colon it would open a stream.
    if units.is_empty()
        || name == "."
        || name == ".."
        || units.iter().any(|unit| SEPARATORS.contains(unit))
    {
        return Err(invalid("not the name of one entry"));
    }
    let as_folder =
        |units: &mut [u16]| open_from(folder, units, access | FOLDER_ACCESS, FILE_DIRECTORY_FILE);
    let as_file = |units: &mut [u16]| open_from(folder, units, access, FILE_NON_DIRECTORY_FILE);
    let opened = if folder_first {
        match as_folder(&mut units) {
            Err(status) if status == STATUS_NOT_A_DIRECTORY => as_file(&mut units),
            other => other,
        }
    } else {
        match as_file(&mut units) {
            Err(status) if status == STATUS_FILE_IS_A_DIRECTORY => as_folder(&mut units),
            other => other,
        }
    };
    opened.map_err(status_error)
}

/// Opens what `file` holds once more, with `access`: the same entry, whatever its name is by
/// now. For a right the entry's access list gave only after `file` was opened.
pub(crate) fn opened_again(file: &File, access: u32) -> io::Result<File> {
    open_from(file, &mut [], access, NTCREATEFILE_CREATE_OPTIONS(0)).map_err(status_error)
}

/// The names in the folder `folder` holds, read from its own handle, each with whether the
/// listing called it a folder. `folder` must have been opened to be listed.
pub(crate) fn names_in(folder: &File) -> io::Result<Vec<(std::ffi::OsString, bool)>> {
    use std::os::windows::ffi::OsStringExt;

    /// The room for one answer, in words of eight bytes: several hundred names.
    const WORDS: usize = 8192;
    let mut names = Vec::new();
    let mut answer = vec![0_u64; WORDS];
    let mut class = FileFullDirectoryRestartInfo;
    loop {
        // SAFETY: the handle is the open folder's, borrowed for the call; the buffer is
        // `WORDS` words of eight bytes, aligned for the records the system writes into it, and
        // lives until the call returns.
        let read = unsafe {
            GetFileInformationByHandleEx(
                HANDLE(folder.as_raw_handle()),
                class,
                answer.as_mut_ptr().cast(),
                (WORDS * 8) as u32,
            )
        };
        if let Err(error) = read {
            let error = os_error(&error);
            if error.raw_os_error() == Some(ERROR_NO_MORE_FILES.0 as i32) {
                return Ok(names);
            }
            return Err(error);
        }
        class = FileFullDirectoryInfo;
        let bytes: Vec<u8> = answer.iter().flat_map(|word| word.to_ne_bytes()).collect();
        let listed = crate::account::lists::listed(&bytes)
            .ok_or_else(|| invalid("a folder's listing is not in the system's documented shape"))?;
        names.extend(
            listed
                .into_iter()
                .map(|(name, folder)| (std::ffi::OsString::from_wide(&name), folder)),
        );
    }
}

/// The final path the system gives an open file or folder, with the drive letter
/// (`\\?\C:\…`): where the entry the handle holds is now, whatever path it was opened by.
pub(crate) fn final_path(file: &File) -> io::Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;

    let mut buffer = vec![0_u16; 512];
    loop {
        // SAFETY: the handle is the live one `file` owns, borrowed for the call; the call
        // writes at most `buffer.len()` units into the buffer it is handed and returns how
        // many it wrote, or the size it needs when the buffer is too small.
        let written = unsafe {
            GetFinalPathNameByHandleW(
                HANDLE(file.as_raw_handle()),
                &mut buffer,
                FILE_NAME_NORMALIZED,
            )
        };
        let written = written as usize;
        if written == 0 {
            return Err(io::Error::last_os_error());
        }
        if written < buffer.len() {
            buffer.truncate(written);
            return Ok(std::ffi::OsString::from_wide(&buffer).into());
        }
        if written > 1 << 16 {
            return Err(invalid("the final path is longer than a path can be"));
        }
        buffer.resize(written + 1, 0);
    }
}

/// How many names the file `file` holds has. With more than one it is reached from elsewhere
/// on its volume by another of them, and what is written to it through this handle is written
/// to the file there too.
pub(crate) fn names_of(file: &File) -> io::Result<u32> {
    let mut said = FILE_STANDARD_INFO::default();
    // SAFETY: the handle is the live one `file` owns, borrowed for the call; `said` is a live
    // place of the structure this class of information fills, and its size is the one handed.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileStandardInfo,
            (&raw mut said).cast(),
            size_of::<FILE_STANDARD_INFO>() as u32,
        )
    }
    .map_err(|e| os_error(&e))?;
    Ok(said.NumberOfLinks)
}

/// Which file `file` holds, whatever name it was opened by: the serial number of its volume and
/// its own 128-bit id on that volume. Two names of one file give the same.
pub(crate) fn identity_of(file: &File) -> io::Result<(u64, [u8; 16])> {
    let mut said = FILE_ID_INFO::default();
    // SAFETY: the handle is the live one `file` owns, borrowed for the call; `said` is a live
    // place of the structure this class of information fills, and its size is the one handed.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&raw mut said).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    }
    .map_err(|e| os_error(&e))?;
    Ok((said.VolumeSerialNumber, said.FileId.Identifier))
}

/// The parts `parts` of the security of what `file` holds, read through the handle: a
/// descriptor as the system lays it out, every part at an offset inside it.
pub(crate) fn security_of(file: &File, parts: u32) -> io::Result<Vec<u8>> {
    let handle = HANDLE(file.as_raw_handle());
    // The size is asked first; a list that grew in between is asked again.
    for _ in 0..4 {
        let mut needed = 0_u32;
        // SAFETY: the documented way to ask for the size: no buffer, which fails with
        // "insufficient buffer" and writes the size wanted into `needed`.
        let _ = unsafe { GetKernelObjectSecurity(handle, parts, None, 0, &raw mut needed) };
        if needed == 0 {
            return Err(io::Error::last_os_error());
        }
        // Whole machine words, so that the structure at its start is aligned.
        let mut words = vec![0_usize; (needed as usize).div_ceil(size_of::<usize>())];
        let room = (words.len() * size_of::<usize>()) as u32;
        // SAFETY: `words` is `room` bytes long and lives until the call returns; `needed` is a
        // live place for the length used.
        let read = unsafe {
            GetKernelObjectSecurity(
                handle,
                parts,
                Some(PSECURITY_DESCRIPTOR(words.as_mut_ptr().cast())),
                room,
                &raw mut needed,
            )
        };
        match read {
            Ok(()) => {
                return Ok(words
                    .iter()
                    .flat_map(|word| word.to_ne_bytes())
                    .take(needed as usize)
                    .collect());
            }
            Err(error) => {
                let error = os_error(&error);
                if error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER.0 as i32) {
                    return Err(error);
                }
            }
        }
    }
    Err(invalid(
        "an entry's security kept growing while it was read",
    ))
}

/// Sets the parts `parts` of the security of what `file` holds from `descriptor`, through the
/// handle: of that one entry, and of nothing below it.
pub(crate) fn set_security(file: &File, parts: u32, descriptor: &[u8]) -> io::Result<()> {
    const WORD: usize = size_of::<usize>();
    // Whole machine words, so that the structure at its start is aligned.
    let mut words = vec![0_usize; descriptor.len().div_ceil(WORD)];
    for (word, chunk) in words.iter_mut().zip(descriptor.chunks(WORD)) {
        let mut bytes = [0_u8; WORD];
        bytes[..chunk.len()].copy_from_slice(chunk);
        *word = usize::from_ne_bytes(bytes);
    }
    // SAFETY: the handle is the live one `file` owns, borrowed for the call; `words` holds the
    // descriptor, aligned, and lives until the call returns. The system copies a descriptor
    // a program hands it and checks every length in it before it reads by them, so one that is
    // not well formed is refused, and nothing of this process is written.
    unsafe {
        SetKernelObjectSecurity(
            HANDLE(file.as_raw_handle()),
            OBJECT_SECURITY_INFORMATION(parts),
            PSECURITY_DESCRIPTOR(words.as_mut_ptr().cast()),
        )
    }
    .map_err(|e| os_error(&e))
}

/// The connection to the local security authority, closed when this is dropped.
struct Authority(HANDLE);

impl Drop for Authority {
    fn drop(&mut self) {
        // SAFETY: the handle is the one the connection gave, closed once, here.
        unsafe {
            let _ = LsaDeregisterLogonProcess(self.0);
        }
    }
}

/// The system's code of an authority's status, as an error; `Ok` for a success.
fn authority(status: NTSTATUS) -> io::Result<()> {
    if status.0 >= 0 {
        return Ok(());
    }
    // SAFETY: a plain conversion of a value.
    let code = unsafe { LsaNtStatusToWinError(status) };
    Err(io::Error::from_raw_os_error(code as i32))
}

/// The name of the authentication package of local accounts.
const LOCAL_PACKAGE: &[u8] = b"MICROSOFT_AUTHENTICATION_PACKAGE_V1_0";
/// Who asks for the logon, as the system records it.
const ORIGIN: &[u8] = b"Ever Fire";
/// The source a token names, eight characters at most.
const SOURCE: [u8; 8] = *b"CloFire\0";

/// An authority's string over `text`, which must outlive it.
fn authority_string(text: &[u8]) -> io::Result<LSA_STRING> {
    let length = u16::try_from(text.len()).map_err(|_| invalid("a name too long"))?;
    Ok(LSA_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: PSTR(text.as_ptr().cast_mut()),
    })
}

/// The buffer of a service-for-user logon of `user` of `domain` (D-F19-68): the structure the
/// system reads, then the two names it points at, in whole machine words so that the structure
/// is aligned. Making it calls nothing of the system.
fn s4u_buffer(user: &str, domain: &str) -> io::Result<Vec<u64>> {
    let header = size_of::<MSV1_0_S4U_LOGON>();
    let layout = crate::account::s4u_logon(header, user, domain)
        .ok_or_else(|| invalid("a name too long for a logon"))?;
    let mut buffer = vec![0_u64; layout.bytes.len().div_ceil(size_of::<u64>())];
    let base = buffer.as_mut_ptr().cast::<u8>();
    // SAFETY: the buffer holds at least `layout.bytes.len()` bytes, and the two do not overlap.
    unsafe { std::ptr::copy_nonoverlapping(layout.bytes.as_ptr(), base, layout.bytes.len()) };
    // SAFETY: each offset is inside the buffer (the layout put the name there), whose storage
    // stays where it is when the vector itself is moved.
    let at = |offset: usize| PWSTR(unsafe { base.add(offset) }.cast());
    let logon = MSV1_0_S4U_LOGON {
        MessageType: MsV1_0S4ULogon,
        Flags: 0,
        UserPrincipalName: LSA_UNICODE_STRING {
            Length: layout.user.1,
            MaximumLength: layout.user.1,
            Buffer: at(layout.user.0),
        },
        DomainName: LSA_UNICODE_STRING {
            Length: layout.domain.1,
            MaximumLength: layout.domain.1,
            Buffer: at(layout.domain.0),
        },
    };
    // SAFETY: the buffer begins with `header` bytes left for exactly this structure, aligned
    // for it as a machine word is.
    unsafe { buffer.as_mut_ptr().cast::<MSV1_0_S4U_LOGON>().write(logon) };
    Ok(buffer)
}

/// A primary token of the computer's own user `name`, logged on without a password through a
/// service-for-user batch logon (D-F19-68). Only a caller that may act as part of the operating
/// system (`LocalSystem`) gets one that can start a process; anyone else's start with it is
/// refused by the system.
fn logon(name: &str) -> io::Result<OwnedHandle> {
    let buffer = s4u_buffer(name, &computer_name()?)?;
    let length =
        u32::try_from(size_of_val(buffer.as_slice())).map_err(|_| invalid("a logon too long"))?;
    let mut handle = HANDLE::default();
    // SAFETY: `handle` is a live place for the connection's handle, closed by `Authority`.
    authority(unsafe { LsaConnectUntrusted(&raw mut handle) })?;
    let connection = Authority(handle);
    let package_name = authority_string(LOCAL_PACKAGE)?;
    let mut package = 0_u32;
    // SAFETY: the connection is open; the name's text lives until the call returns; `package`
    // is a live place for the result.
    authority(unsafe {
        LsaLookupAuthenticationPackage(connection.0, &raw const package_name, &raw mut package)
    })?;
    let origin = authority_string(ORIGIN)?;
    let mut source = TOKEN_SOURCE {
        SourceName: SOURCE.map(|byte| byte as i8),
        SourceIdentifier: LUID::default(),
    };
    // SAFETY: a live place for a new identifier.
    unsafe { AllocateLocallyUniqueId(&raw mut source.SourceIdentifier) }
        .map_err(|e| os_error(&e))?;
    let mut profile: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut profile_bytes = 0_u32;
    let mut session = LUID::default();
    let mut token = HANDLE::default();
    let mut quotas = QUOTA_LIMITS::default();
    let mut detail = 0_i32;
    // SAFETY: the connection is open; `origin`, the logon's buffer (whose strings point inside
    // it) and `source` live until the call returns, and `length` is the buffer's size; every
    // result is a live place. The profile the system returns is released below, once.
    let status = unsafe {
        LsaLogonUser(
            connection.0,
            &raw const origin,
            SECURITY_LOGON_TYPE::Batch,
            package,
            buffer.as_ptr().cast(),
            length,
            None,
            &raw const source,
            &raw mut profile,
            &raw mut profile_bytes,
            &raw mut session,
            &raw mut token,
            &raw mut quotas,
            &raw mut detail,
        )
    };
    if !profile.is_null() {
        // SAFETY: the system allocated the profile for this call; it is released once, here.
        unsafe {
            let _ = LsaFreeReturnBuffer(profile);
        }
    }
    authority(status)?;
    // SAFETY: the logon succeeded, so `token` is a new, valid handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(token.0) })
}

// ── what a process is given, in the system's own encoding ────────────────────

/// `text` as the system's wide string, ending in a NUL.
fn wide(text: &OsStr) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = text.encode_wide().collect();
    if wide.contains(&0) {
        return Err(invalid("a NUL cannot be passed to a program"));
    }
    wide.push(0);
    Ok(wide)
}

/// The argument array as the one string this system passes to a program.
///
/// Windows has no argument array: a program is handed one string and splits it itself. Every
/// argument is therefore written in the encoding the system's own splitting rules undo — in
/// quotes, a quote preceded by a backslash, and a run of backslashes doubled where a quote
/// follows it — so that a program which follows those rules receives the array element for
/// element. Nothing is joined that could be split differently, and no interpreter sees the
/// string: `%`, `^` and `&` are ordinary characters to the creation call.
fn command_line(program: &Path, arguments: &[String]) -> io::Result<Vec<u16>> {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;

    let name: Vec<u16> = program.as_os_str().encode_wide().collect();
    if name.contains(&QUOTE) || name.contains(&0) {
        return Err(invalid("the program's path cannot be passed to it"));
    }
    // The program's own name comes first and is read by a simpler rule: up to the next quote.
    let mut line = vec![QUOTE];
    line.extend(name);
    line.push(QUOTE);

    for argument in arguments {
        if argument.contains('\0') {
            return Err(invalid("a NUL cannot be passed to a program"));
        }
        line.push(u16::from(b' '));
        line.push(QUOTE);
        let mut backslashes = 0_usize;
        for unit in argument.encode_utf16() {
            if unit == BACKSLASH {
                backslashes += 1;
            } else {
                if unit == QUOTE {
                    // The backslashes before a quote are doubled, and one more escapes it.
                    line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
                }
                backslashes = 0;
            }
            line.push(unit);
        }
        // Those before the closing quote are doubled, so that it still closes.
        line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
        line.push(QUOTE);
    }
    line.push(0);
    Ok(line)
}

/// The environment as the system's block: `name=value` strings, each ending in a NUL, sorted
/// by name without regard to case, and one more NUL at the end.
fn environment_block(environment: &[(String, String)]) -> io::Result<Vec<u16>> {
    let mut sorted: Vec<&(String, String)> = environment.iter().collect();
    sorted.sort_by_key(|(name, _)| name.to_uppercase());
    let mut block = Vec::new();
    for (name, value) in sorted {
        if name.is_empty() || name.contains(['=', '\0']) || value.contains('\0') {
            return Err(invalid(
                "an environment variable cannot be passed to a program",
            ));
        }
        block.extend(name.encode_utf16());
        block.push(u16::from(b'='));
        block.extend(value.encode_utf16());
        block.push(0);
    }
    if block.is_empty() {
        // An empty block is two NULs, not one.
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

// ── a process, afterwards ────────────────────────────────────────────────────

impl Process {
    /// The process id, for records. Never used to find the process again.
    pub(crate) fn id(&self) -> u32 {
        self.id
    }

    /// Waits at most `timeout` for the process to end. `Some`: it has, with this exit code.
    pub(crate) fn wait(&self, timeout: Duration) -> io::Result<Option<u32>> {
        // The largest value means "for ever" to the system; a wait here is always bounded.
        let millis = u32::try_from(timeout.as_millis())
            .unwrap_or(u32::MAX)
            .min(u32::MAX - 1);
        // SAFETY: the handle is owned by `self`, valid for this call, and carries the right
        // to wait on it, as every handle from a creation does.
        let waited = unsafe { WaitForSingleObject(raw(&self.handle), millis) };
        if waited == WAIT_TIMEOUT {
            return Ok(None);
        }
        if waited != WAIT_OBJECT_0 {
            return Err(io::Error::last_os_error());
        }
        let mut code = 0_u32;
        // SAFETY: the handle is valid and `code` is a live place for the result.
        unsafe { GetExitCodeProcess(raw(&self.handle), &raw mut code) }
            .map_err(|e| os_error(&e))?;
        Ok(Some(code))
    }

    /// The system's own creation time of the process: intervals of 100 nanoseconds since
    /// 1601-01-01 UTC, exactly as given. `None`: the system refused to say.
    pub(crate) fn created(&self) -> Option<u64> {
        let mut creation = FILETIME::default();
        let (mut exit, mut kernel, mut user) = (creation, creation, creation);
        // SAFETY: the handle is valid and the four pointers are live places for the results.
        unsafe {
            GetProcessTimes(
                raw(&self.handle),
                &raw mut creation,
                &raw mut exit,
                &raw mut kernel,
                &raw mut user,
            )
        }
        .ok()?;
        Some(u64::from(creation.dwHighDateTime) << 32 | u64::from(creation.dwLowDateTime))
    }

    /// Asks the process to end, with the console's break event. Returns whether the event
    /// was sent: it can be only when the process shares Fire's console.
    pub(crate) fn ask(&self) -> bool {
        if !self.console {
            return false;
        }
        // SAFETY: plain values. The id names the group this module created with this process
        // as its leader, and the handle held in `self` keeps the system from giving the id to
        // anything else, so the event can reach only that group. The id is never nought,
        // which would mean every process of the console.
        self.id != 0 && unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, self.id) }.is_ok()
    }
}

// ── what a process holds, and what the machine is doing ──────────────────────

/// The counters the figures of a sample are read from on this system.
pub(crate) const COUNTER_NAMES: CounterNames = CounterNames {
    resident_bytes: "WorkingSetSize",
    resident_peak_bytes: "PeakWorkingSetSize",
    private_bytes: "PrivateUsage",
    cpu_ms: "GetProcessTimes",
};

fn count(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

impl Process {
    /// What the process holds now: its working set, the peak of it, its private commit, and
    /// the processor time it has used. Of the process itself, not of what it started.
    pub(crate) fn counters(&self) -> Counters {
        let mut counters = Counters::default();
        let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
        // SAFETY: the handle is valid. `memory` is the extended structure, which begins with
        // the plain one the pointer is typed as, and the length passed is the extended size,
        // which is how the call is told which of the two it is filling.
        let read = unsafe {
            GetProcessMemoryInfo(
                raw(&self.handle),
                (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>(),
                size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            )
        };
        if read.is_ok() {
            counters.resident_bytes = Some(memory.WorkingSetSize as u64);
            counters.resident_peak_bytes = Some(memory.PeakWorkingSetSize as u64);
            counters.private_bytes = Some(memory.PrivateUsage as u64);
        }
        let mut creation = FILETIME::default();
        let (mut exit, mut kernel, mut user) = (creation, creation, creation);
        // SAFETY: the handle is valid and the four pointers are live places for the results.
        let read = unsafe {
            GetProcessTimes(
                raw(&self.handle),
                &raw mut creation,
                &raw mut exit,
                &raw mut kernel,
                &raw mut user,
            )
        };
        if read.is_ok() {
            // Intervals of 100 nanoseconds: ten thousand to the millisecond.
            counters.cpu_ms = Some((count(kernel) + count(user)) / 10_000);
        }
        counters
    }

    /// The full path of the program the process runs. `None`: the system refused to say.
    pub(crate) fn program(&self) -> Option<PathBuf> {
        use std::os::windows::ffi::OsStringExt;

        let mut name = vec![0_u16; 32_768];
        let mut length = name.len() as u32;
        // SAFETY: the handle is valid; `name` is writable for `length` units, and `length` is
        // a live place the call writes the number of units it used into.
        unsafe {
            QueryFullProcessImageNameW(
                raw(&self.handle),
                PROCESS_NAME_WIN32,
                PWSTR(name.as_mut_ptr()),
                &raw mut length,
            )
        }
        .ok()?;
        let used = name.get(..length as usize)?;
        Some(PathBuf::from(std::ffi::OsString::from_wide(used)))
    }
}

/// The machine's processor time so far. `None`: the system refused to say.
pub(crate) fn machine_time() -> Option<MachineTime> {
    let mut idle = FILETIME::default();
    let (mut kernel, mut user) = (idle, idle);
    // SAFETY: the three pointers are live places for the results.
    unsafe {
        GetSystemTimes(
            Some(&raw mut idle),
            Some(&raw mut kernel),
            Some(&raw mut user),
        )
    }
    .ok()?;
    // The system counts idle time as part of kernel time.
    Some(MachineTime {
        idle: count(idle),
        total: count(kernel) + count(user),
    })
}

// ── a process named by a record ──────────────────────────────────────────────

/// Opens the running process that has `id`. `None`: there is none this user may open.
///
/// **This is where a process id comes from outside.** Its only callers are
/// [`end_if_started_here`] and the tests of it.
fn open_recorded(id: u32) -> Option<Process> {
    // SAFETY: plain values; the result is a new handle or an error. The rights asked for are
    // the three the reconciliation uses: to read the creation time and the program, to wait,
    // and to end.
    let handle = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE,
            false,
            id,
        )
    }
    .ok()?;
    // SAFETY: the call succeeded, so the handle is valid and owned by nobody else.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    Some(Process {
        handle,
        id,
        console: false,
    })
}

/// Ends the process a record names — **only if it is the process Fire started** (spec F10,
/// D-F10-21): a process with that id is running, **and** its creation time is the recorded
/// one, **and** its program is the recorded file. On any other finding nothing is touched.
///
/// From the moment the process is opened the handle names it for good — the system does not
/// give its id to another while the handle is open — so the three checks and the end are all
/// of one and the same process.
pub(crate) fn end_if_started_here(
    id: u32,
    started: ProcessStart,
    program: &Path,
    wait: Duration,
) -> Recorded {
    let Some(found) = open_recorded(id) else {
        return Recorded::NoProcess;
    };
    match found.wait(Duration::ZERO) {
        Ok(None) => {}
        // A process that has ended can still be opened while someone holds a handle to it.
        Ok(Some(_)) => return Recorded::NoProcess,
        Err(_) => return Recorded::Unreadable,
    }
    match found.created() {
        Some(ticks) if started.clock == StartClock::WindowsFiletime && ticks == started.ticks => {}
        Some(_) => return Recorded::AnotherCreationTime,
        None => return Recorded::Unreadable,
    }
    match found.program() {
        Some(path) if super::same_file(&path, program) => {}
        Some(_) => return Recorded::AnotherProgram,
        None => return Recorded::Unreadable,
    }
    // SAFETY: the handle is valid and carries the right to end the process. All three checks
    // above were made through this same handle.
    if unsafe { TerminateProcess(raw(&found.handle), ENDED_BY_FIRE) }.is_err() {
        return Recorded::NotGone;
    }
    match found.wait(wait) {
        Ok(Some(_)) => Recorded::Ended,
        _ => Recorded::NotGone,
    }
}

/// What a record of the running process `id` would hold. For the tests of the reconciliation.
#[cfg(test)]
pub(crate) fn identity(id: u32) -> Option<(ProcessStart, PathBuf)> {
    let found = open_recorded(id)?;
    let started = ProcessStart {
        ticks: found.created()?,
        clock: StartClock::WindowsFiletime,
    };
    Some((started, found.program()?))
}

// ── the loopback listener ────────────────────────────────────────────────────

/// A listener on `127.0.0.1` at `port` that no second socket can be bound beside (spec F10,
/// D-F10-28). This system documents cases in which a second socket that asks to reuse an
/// address is bound beside the first and takes its connections; the exclusive option, set
/// before the bind, rules out every one of them.
pub(crate) fn exclusive_listener(port: u16) -> io::Result<TcpListener> {
    listener(port, SO_EXCLUSIVEADDRUSE)
}

/// A listening socket on the loopback address with one option set before it is bound.
fn listener(port: u16, option: i32) -> io::Result<TcpListener> {
    /// How many connections may wait to be accepted.
    const BACKLOG: i32 = 128;

    fn refused() -> io::Error {
        // SAFETY: no argument; reads the calling thread's last socket error.
        io::Error::from_raw_os_error(unsafe { WSAGetLastError() }.0)
    }

    let mut started = WSADATA::default();
    // SAFETY: `started` is a live place for the result. The sockets library counts its
    // starts, so starting it again beside the standard library's own start is allowed.
    let code = unsafe { WSAStartup(0x0202, &raw mut started) };
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code));
    }
    // SAFETY: plain values: a stream socket of the internet family, no protocol information,
    // and the flag that keeps a child process from inheriting it.
    let socket = unsafe {
        WSASocketW(
            i32::from(AF_INET.0),
            SOCK_STREAM.0,
            IPPROTO_TCP.0,
            None,
            0,
            WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT,
        )
    }
    .map_err(|e| os_error(&e))?;
    // SAFETY: the call succeeded, so the socket is valid and owned by nobody else; it is
    // closed once, when this value is dropped — on every early return below too.
    let socket = unsafe { OwnedSocket::from_raw_socket(socket.0 as RawSocket) };
    let raw_socket = SOCKET(socket.as_raw_socket() as usize);

    let on = 1_i32.to_ne_bytes();
    // SAFETY: the socket is valid, and the option's value is four live bytes holding "on".
    if unsafe { setsockopt(raw_socket, SOL_SOCKET, option, Some(&on)) } == SOCKET_ERROR {
        return Err(refused());
    }
    let address = SOCKADDR_IN {
        sin_family: AF_INET,
        sin_port: port.to_be(),
        sin_addr: IN_ADDR {
            S_un: IN_ADDR_0 {
                S_addr: u32::from_ne_bytes(Ipv4Addr::LOCALHOST.octets()),
            },
        },
        sin_zero: [0; 8],
    };
    // SAFETY: the socket is valid; `address` is a live internet address, which is what the
    // general address type the pointer is cast to stands for, and the length is its size.
    let bound = unsafe {
        bind(
            raw_socket,
            (&raw const address).cast::<SOCKADDR>(),
            size_of::<SOCKADDR_IN>() as i32,
        )
    };
    if bound == SOCKET_ERROR {
        return Err(refused());
    }
    // SAFETY: the socket is valid and bound.
    if unsafe { listen(raw_socket, BACKLOG) } == SOCKET_ERROR {
        return Err(refused());
    }
    Ok(TcpListener::from(socket))
}

/// The processor time this program has used so far, in milliseconds. `None`: the system
/// refused to say.
pub(crate) fn own_cpu_ms() -> Option<u64> {
    let mut creation = FILETIME::default();
    let (mut exit, mut kernel, mut user) = (creation, creation, creation);
    // SAFETY: the pseudo-handle of the current process is always valid and needs no closing,
    // and the four pointers are live places for the results.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &raw mut creation,
            &raw mut exit,
            &raw mut kernel,
            &raw mut user,
        )
    }
    .ok()?;
    // The system counts in units of a hundred nanoseconds.
    Some((count(kernel) + count(user)) / 10_000)
}

// ── being asked to end (D-F10-21) ────────────────────────────────────────────

/// How long the handler keeps a closing console waiting for the orderly stop. The system
/// allows a handler about five seconds before it ends the program regardless.
const CLOSE_WAIT: Duration = Duration::from_secs(4);

/// The console's handler. The system calls it on a thread it makes for the purpose — not in
/// the middle of another thread's work — so it may wait; it still does nothing but set the
/// flag and, for an event after which the system ends the program as soon as this returns
/// (the console closing, a logoff, a shutdown), wait for the stop the flag asked for.
extern "system" fn console_handler(kind: u32) -> windows::core::BOOL {
    crate::interrupt::ASKED.store(true, std::sync::atomic::Ordering::SeqCst);
    if kind != CTRL_C_EVENT && kind != CTRL_BREAK_EVENT {
        let until = std::time::Instant::now() + CLOSE_WAIT;
        while !crate::interrupt::FINISHED.load(std::sync::atomic::Ordering::SeqCst)
            && std::time::Instant::now() < until
        {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    // Handled: the system's own handler, which would end the program, is not called.
    true.into()
}

pub(crate) fn watch_for_end() -> io::Result<()> {
    // SAFETY: the routine is a function of this module, which lives as long as the program
    // and touches two atomics and the clock; registering it has no other precondition, and
    // nothing is passed that the system keeps besides that function's address.
    unsafe { SetConsoleCtrlHandler(Some(console_handler), true) }.map_err(io::Error::other)
}

pub(crate) fn ask_to_end(id: u32) -> io::Result<()> {
    // SAFETY: no pointer is passed. The event goes to the process group `id` leads on this
    // program's console and to no other process: the caller holds the handle of that child.
    unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, id) }.map_err(io::Error::other)
}

// ── the firewall's rules, read (spec F10, D-F10-68) ──────────────────────────

/// The program the firewall rule named `name` blocks every outgoing connection of. `None`: no
/// rule has that name. A rule of that name that is not an enabled outgoing block is refused:
/// it is not counted as Fire's. Read through the firewall's own interface, so nothing depends
/// on the system's language; nothing is changed.
pub(crate) fn firewall_rule(name: &str) -> io::Result<Option<String>> {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, VARIANT_TRUE};
    use windows::Win32::NetworkManagement::WindowsFirewall::{
        INetFwPolicy2, NET_FW_ACTION_BLOCK, NET_FW_RULE_DIR_OUT, NetFwPolicy2,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::core::{BSTR, HRESULT};

    // SAFETY: plain values. The call prepares this thread for the system's components; a
    // thread already prepared answers so, and either way the calls below can be made.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    // SAFETY: the class and the interface are the system's own, created in this process.
    let policy: INetFwPolicy2 =
        unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| os_error(&e))?;
    // SAFETY: `policy` is a live interface of the system's.
    let rules = unsafe { policy.Rules() }.map_err(|e| os_error(&e))?;
    // SAFETY: `rules` is a live interface; the name is owned and alive for the call.
    let rule = match unsafe { rules.Item(&BSTR::from(name)) } {
        Ok(rule) => rule,
        Err(error) if error.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) => {
            return Ok(None);
        }
        Err(error) => return Err(os_error(&error)),
    };
    // SAFETY: `rule` is a live interface of a rule; each call reads one of its members.
    let (direction, action, enabled, program) = unsafe {
        (
            rule.Direction(),
            rule.Action(),
            rule.Enabled(),
            rule.ApplicationName(),
        )
    };
    let blocks = direction.is_ok_and(|direction| direction == NET_FW_RULE_DIR_OUT)
        && action.is_ok_and(|action| action == NET_FW_ACTION_BLOCK)
        && enabled.is_ok_and(|enabled| enabled == VARIANT_TRUE);
    match program {
        Ok(program) if blocks && !program.is_empty() => Ok(Some(program.to_string())),
        _ => Err(invalid(
            "a firewall rule of that name is not a block of one program",
        )),
    }
}

/// What the tests of the account's acts ask of the system beside the acts themselves
/// (`account::handles`): a junction to put in an entry's place, who the test is, and the
/// system's own reading of what an act wrote. Everything is done to folders of the test's own.
#[cfg(test)]
pub(crate) mod testing {
    use windows::Win32::Security::Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW;
    use windows::Win32::Security::CheckTokenMembership;
    use windows::Win32::System::IO::DeviceIoControl;

    use super::*;

    /// The identifier of the account the test runs as.
    pub(crate) fn own_identifier() -> String {
        super::own_identifier().expect("a process can read who it runs as")
    }

    /// Whether the test may act as the Administrators group: the group is in its token, and in
    /// effect.
    pub(crate) fn among_administrators() -> bool {
        let Ok(group) = Sid::from_text(ADMINISTRATORS) else {
            return false;
        };
        let mut member = windows::core::BOOL(0);
        // SAFETY: no token is handed, so the call reads this thread's own; the identifier is
        // valid and alive for the call; `member` is a live place for the answer.
        let asked = unsafe { CheckTokenMembership(None, group.get(), &raw mut member) };
        asked.is_ok() && member.as_bool()
    }

    /// Makes the folder `link`, which must not be there, a junction to the folder `target`:
    /// what any account may do in a folder it may write in.
    pub(crate) fn make_junction(link: &Path, target: &Path) -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;

        const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
        const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;

        let units = |text: &str| -> Vec<u16> { text.encode_utf16().collect() };
        let print = target.to_string_lossy().into_owned();
        let substitute = units(&format!(r"\??\{print}"));
        let print = units(&print);
        let size = |count: usize| u16::try_from(count * 2).map_err(io::Error::other);
        let path_bytes = size(substitute.len() + 1 + print.len() + 1)?;
        let mut buffer: Vec<u8> = Vec::new();
        buffer.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
        buffer.extend_from_slice(&(8 + path_bytes).to_le_bytes());
        buffer.extend_from_slice(&0_u16.to_le_bytes());
        buffer.extend_from_slice(&0_u16.to_le_bytes());
        buffer.extend_from_slice(&size(substitute.len())?.to_le_bytes());
        buffer.extend_from_slice(&size(substitute.len() + 1)?.to_le_bytes());
        buffer.extend_from_slice(&size(print.len())?.to_le_bytes());
        for unit in substitute.iter().chain(&[0]).chain(&print).chain(&[0]) {
            buffer.extend_from_slice(&unit.to_le_bytes());
        }
        std::fs::create_dir(link)?;
        let folder = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(link)?;
        let length = u32::try_from(buffer.len()).map_err(io::Error::other)?;
        // SAFETY: the handle is the live one `folder` owns; the input buffer is a whole
        // mount-point reparse buffer of `length` bytes that outlives the call; no output is
        // asked for.
        unsafe {
            DeviceIoControl(
                HANDLE(folder.as_raw_handle()),
                FSCTL_SET_REPARSE_POINT,
                Some(buffer.as_ptr().cast()),
                length,
                None,
                0,
                None,
                None,
            )
        }
        .map_err(|e| os_error(&e))
    }

    /// The parts `parts` of the security of what `file` holds, in the system's own description
    /// language and by the system's own reading of it.
    pub(crate) fn described(file: &File, parts: u32) -> String {
        let bytes = security_of(file, parts).expect("the test may read its own entry");
        // Whole machine words, so that the structure at its start is aligned.
        let mut words = vec![0_usize; bytes.len().div_ceil(size_of::<usize>())];
        for (word, chunk) in words.iter_mut().zip(bytes.chunks(size_of::<usize>())) {
            let mut padded = [0_u8; size_of::<usize>()];
            padded[..chunk.len()].copy_from_slice(chunk);
            *word = usize::from_ne_bytes(padded);
        }
        let mut text = PWSTR::null();
        // SAFETY: `words` holds a descriptor the system itself handed over, aligned, alive for
        // the call; `text` is a live place for the result, which the system allocates and
        // `LocalMemory` releases.
        unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                PSECURITY_DESCRIPTOR(words.as_mut_ptr().cast()),
                SDDL_REVISION_1,
                OBJECT_SECURITY_INFORMATION(parts),
                &raw mut text,
                None,
            )
        }
        .expect("the system describes what it handed over");
        let _text = LocalMemory(text.0.cast());
        // SAFETY: the conversion succeeded, so `text` is a NUL-ended string the system made.
        unsafe { text.to_string() }.expect("a description is text")
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Networking::WinSock::SO_REUSEADDR;

    use super::*;

    /// A-F19-30 (spec F19, D-F19-68), as the system will read it: the logon's structure at the
    /// start of the buffer, each string's length in bytes and its address inside the buffer.
    /// Making the buffer calls nothing of the system; the logon itself runs nowhere here.
    #[test]
    fn the_logons_structure_points_at_the_two_names_inside_its_buffer() {
        let buffer = s4u_buffer("EverFireEngine", "EXAMPLE-PC").unwrap();
        let base = buffer.as_ptr().cast::<u8>();
        // SAFETY: the buffer begins with the structure `s4u_buffer` wrote, aligned.
        let logon = unsafe { &*buffer.as_ptr().cast::<MSV1_0_S4U_LOGON>() };
        assert_eq!(logon.MessageType, MsV1_0S4ULogon);
        assert_eq!(logon.Flags, 0);
        let read = |string: &LSA_UNICODE_STRING| {
            let at = string.Buffer.0.cast::<u8>() as usize - base as usize;
            assert!(at >= size_of::<MSV1_0_S4U_LOGON>());
            assert!(at + usize::from(string.Length) <= size_of_val(buffer.as_slice()));
            // SAFETY: the string lies inside the buffer, as the two checks above say.
            let units = unsafe {
                std::slice::from_raw_parts(string.Buffer.0, usize::from(string.Length) / 2)
            };
            String::from_utf16(units).unwrap()
        };
        assert_eq!(read(&logon.UserPrincipalName), "EverFireEngine");
        assert_eq!(read(&logon.DomainName), "EXAMPLE-PC");
        assert_eq!(logon.UserPrincipalName.Length, 28);
    }

    /// D-F19-66: the look-up only reads. The build machine has no engines' account, and a name
    /// nobody has is none rather than an error.
    #[test]
    fn an_account_the_computer_does_not_have_is_none() {
        assert_eq!(account_sid("NoSuchAccountOfEverFire").unwrap(), None);
        // D-F19-73: the groups of an account nobody has cannot be read; the group's own name
        // is found from its identifier, whatever the system's language.
        assert!(administrator("NoSuchAccountOfEverFire").is_err());
        assert_ne!(administrators_name().unwrap(), "");
    }

    #[test]
    fn a_second_bind_is_refused_even_with_reuse() {
        let first = exclusive_listener(0).unwrap();
        let port = first.local_addr().unwrap().port();
        assert!(exclusive_listener(port).is_err(), "a second exclusive bind");
        assert!(
            TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_err(),
            "a plain second bind"
        );
        assert!(
            listener(port, SO_REUSEADDR).is_err(),
            "a second bind that asks to reuse the port"
        );
        // And it is a listener like any other.
        let client = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        first.accept().unwrap();
        drop(client);
    }

    fn line(arguments: &[&str]) -> String {
        let arguments: Vec<String> = arguments.iter().map(|a| (*a).to_owned()).collect();
        let mut line = command_line(Path::new(r"C:\a b\p.exe"), &arguments).unwrap();
        assert_eq!(line.pop(), Some(0), "the line ends in a NUL");
        String::from_utf16(&line).unwrap()
    }

    #[test]
    fn every_argument_is_quoted_and_a_quote_is_escaped() {
        assert_eq!(line(&[]), r#""C:\a b\p.exe""#);
        assert_eq!(line(&["a", ""]), r#""C:\a b\p.exe" "a" """#);
        assert_eq!(line(&[r#"say "hi""#]), r#""C:\a b\p.exe" "say \"hi\"""#);
        assert_eq!(line(&[r"dir\"]), r#""C:\a b\p.exe" "dir\\""#);
        assert_eq!(line(&[r#"a\\"b"#]), r#""C:\a b\p.exe" "a\\\\\"b""#);
        assert_eq!(line(&["%PATH%", "^&|"]), r#""C:\a b\p.exe" "%PATH%" "^&|""#);
    }

    #[test]
    fn a_nul_is_refused_and_not_cut() {
        assert!(command_line(Path::new("p.exe"), &["a\0b".to_owned()]).is_err());
        assert!(environment_block(&[("A".to_owned(), "b\0".to_owned())]).is_err());
        assert!(environment_block(&[("A=B".to_owned(), "c".to_owned())]).is_err());
    }

    #[test]
    fn the_block_is_sorted_and_ends_in_two_nuls() {
        let block = environment_block(&[
            ("b".to_owned(), "2".to_owned()),
            ("A".to_owned(), "1".to_owned()),
        ])
        .unwrap();
        assert_eq!(String::from_utf16(&block).unwrap(), "A=1\0b=2\0\0");
        assert_eq!(environment_block(&[]).unwrap(), [0, 0]);
    }
}
