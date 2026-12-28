// SPDX-License-Identifier: Apache-2.0
//! The engines' account on Windows, through the system's own interfaces (spec F19, D-F19-66).
//! Compiled for both Windows targets; **run by nothing on the build machine** — each act changes
//! the machine and needs an administrator. fire-cli orders them: the user, its rights, off
//! the sign-in screen; and back, the other way round.
// Calling the operating system means handing it pointers to buffers of this module's own; each
// use below says why it is sound.
#![allow(unsafe_code)]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, HLOCAL, LocalFree, NTSTATUS, WIN32_ERROR};
use windows::Win32::NetworkManagement::NetManagement::{
    UF_DONT_EXPIRE_PASSWD, UF_PASSWD_CANT_CHANGE, UF_SCRIPT, USER_INFO_1, USER_PRIV_USER,
};
use windows::Win32::Security::Authentication::Identity::{
    LSA_HANDLE, LSA_OBJECT_ATTRIBUTES, LSA_UNICODE_STRING, LsaAddAccountRights, LsaClose,
    LsaNtStatusToWinError, LsaOpenPolicy, LsaRemoveAccountRights, POLICY_CREATE_ACCOUNT,
    POLICY_LOOKUP_NAMES,
};
use windows::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::Security::PSID;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, RegCloseKey,
    RegCreateKeyExW, RegDeleteKeyValueW, RegSetValueExW,
};
use windows::core::{PCSTR, PCWSTR, PWSTR, s, w};

use crate::engine_account::{COMMENT, PASSWORD_CHARACTERS, RIGHTS, SIGN_IN_LIST, password_from};

/// `text` as the system's wide string, ending in a NUL.
fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain([0]).collect()
}

/// A system error code as what went wrong, with what was being done.
fn failed(what: &str, code: u32) -> String {
    format!(
        "{what}: {}",
        std::io::Error::from_raw_os_error(i32::try_from(code).unwrap_or(i32::MAX))
    )
}

/// The local security authority's status as what went wrong; `Ok` for a success.
fn authority(what: &str, status: NTSTATUS) -> Result<(), String> {
    if status.0 >= 0 {
        return Ok(());
    }
    // SAFETY: a plain conversion of a value.
    Err(failed(what, unsafe { LsaNtStatusToWinError(status) }))
}

/// A password of the system's generator (D-F19-66), for the one call that makes the account.
pub fn new_password() -> Result<String, String> {
    let mut bytes = [0_u8; PASSWORD_CHARACTERS];
    // SAFETY: the buffer is a live slice the call fills; the system's preferred generator needs
    // no handle.
    let status = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status.0 < 0 {
        return Err(format!(
            "the system's generator refused: {:#010x}",
            status.0
        ));
    }
    Ok(password_from(&bytes))
}

/// `NetUserAdd`: server, level, the user, and the place for the field that was refused.
type NetUserAdd = unsafe extern "system" fn(PCWSTR, u32, *const u8, *mut u32) -> u32;

/// `NetUserDel`: server and user.
type NetUserDel = unsafe extern "system" fn(PCWSTR, PCWSTR) -> u32;

/// A call of the system's account library, which is opened here and not linked: it hands these
/// calls on to another library, and Windows looks for that one in the program's folder first
/// when the library is loaded with the program (spec F17, D-F17-87).
fn account_call(name: PCSTR) -> Result<unsafe extern "system" fn() -> isize, String> {
    // SAFETY: a constant name that ends in a NUL; the library is never unloaded.
    let library = unsafe { LoadLibraryExW(w!("netapi32.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .map_err(|error| format!("the account library: {}", error.message()))?;
    // SAFETY: `library` is the live module above, and `name` a constant that ends in a NUL.
    unsafe { GetProcAddress(library, name) }
        .ok_or_else(|| "the account library lacks a call".to_owned())
}

/// Makes the computer's own user `name` with `password` (`NetUserAdd`, level 1): an ordinary
/// user whose password never expires and cannot be changed, which runs no logon script.
pub fn add_user(name: &str, password: &str) -> Result<(), String> {
    let call = account_call(s!("NetUserAdd"))?;
    // SAFETY: `NetUserAdd` has the parameters and the result of Windows' header.
    let net_user_add: NetUserAdd = unsafe { std::mem::transmute(call) };
    let mut name = wide(name);
    let mut password = wide(password);
    let mut comment = wide(COMMENT);
    let user = USER_INFO_1 {
        usri1_name: PWSTR(name.as_mut_ptr()),
        usri1_password: PWSTR(password.as_mut_ptr()),
        usri1_password_age: 0,
        usri1_priv: USER_PRIV_USER,
        usri1_home_dir: PWSTR::null(),
        usri1_comment: PWSTR(comment.as_mut_ptr()),
        usri1_flags: UF_SCRIPT | UF_DONT_EXPIRE_PASSWD | UF_PASSWD_CANT_CHANGE,
        usri1_script_path: PWSTR::null(),
    };
    let mut wrong = 0_u32;
    // SAFETY: `user` and the three strings it points to end in a NUL and live until the call
    // returns; level 1 is the structure passed; `wrong` is a live place for the field refused.
    let code = unsafe { net_user_add(PCWSTR::null(), 1, (&raw const user).cast(), &raw mut wrong) };
    password.fill(0);
    if code != 0 {
        return Err(failed("NetUserAdd", code));
    }
    Ok(())
}

/// Removes the computer's own user `name` (`NetUserDel`).
pub fn delete_user(name: &str) -> Result<(), String> {
    let call = account_call(s!("NetUserDel"))?;
    // SAFETY: `NetUserDel` has the parameters and the result of Windows' header.
    let net_user_del: NetUserDel = unsafe { std::mem::transmute(call) };
    let name = wide(name);
    // SAFETY: `name` ends in a NUL and lives until the call returns.
    let code = unsafe { net_user_del(PCWSTR::null(), PCWSTR(name.as_ptr())) };
    if code != 0 {
        return Err(failed("NetUserDel", code));
    }
    Ok(())
}

/// An identifier made from its text, released once, when this is dropped.
struct Sid(PSID);

impl Sid {
    fn from_text(text: &str) -> Result<Self, String> {
        let text = wide(text);
        let mut sid = PSID::default();
        // SAFETY: `text` ends in a NUL; `sid` is a live place for the result, which the system
        // allocates and `Drop` releases.
        unsafe { ConvertStringSidToSidW(PCWSTR(text.as_ptr()), &raw mut sid) }
            .map_err(|error| format!("the account's identifier: {}", error.message()))?;
        Ok(Self(sid))
    }
}

impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: the identifier was allocated by the conversion, which documents this release,
        // and is released once, here.
        unsafe {
            LocalFree(Some(HLOCAL(self.0.0)));
        }
    }
}

/// The computer's own policy, opened to give and take rights, closed when this is dropped.
struct Policy(LSA_HANDLE);

impl Policy {
    fn open() -> Result<Self, String> {
        let attributes = LSA_OBJECT_ATTRIBUTES::default();
        let mut handle = LSA_HANDLE::default();
        // SAFETY: no system name is this computer; the attributes are the empty ones the call
        // asks for; `handle` is a live place for the result, closed by `Drop`.
        let status = unsafe {
            LsaOpenPolicy(
                None,
                &raw const attributes,
                u32::try_from(POLICY_CREATE_ACCOUNT | POLICY_LOOKUP_NAMES).unwrap_or(0),
                &raw mut handle,
            )
        };
        authority("LsaOpenPolicy", status)?;
        Ok(Self(handle))
    }
}

impl Drop for Policy {
    fn drop(&mut self) {
        // SAFETY: the handle is the one the policy was opened with, closed once, here.
        unsafe {
            let _ = LsaClose(self.0);
        }
    }
}

/// Gives the account `sid` the batch logon and denies it every sign-in (D-F19-66, [`RIGHTS`]).
pub fn add_rights(sid: &str) -> Result<(), String> {
    let sid = Sid::from_text(sid)?;
    let policy = Policy::open()?;
    let mut names: Vec<Vec<u16>> = RIGHTS
        .iter()
        .map(|right| right.encode_utf16().collect())
        .collect();
    let strings: Vec<LSA_UNICODE_STRING> = names
        .iter_mut()
        .map(|name| {
            let bytes = u16::try_from(name.len() * 2).unwrap_or(0);
            LSA_UNICODE_STRING {
                Length: bytes,
                MaximumLength: bytes,
                Buffer: PWSTR(name.as_mut_ptr()),
            }
        })
        .collect();
    // SAFETY: the policy is open; the identifier is valid; each string's text lives in `names`
    // until the call returns.
    let status = unsafe { LsaAddAccountRights(policy.0, sid.0, &strings) };
    authority("LsaAddAccountRights", status)
}

/// Takes every right of the account `sid` away, and its record in the policy with them.
pub fn remove_rights(sid: &str) -> Result<(), String> {
    let sid = Sid::from_text(sid)?;
    let policy = Policy::open()?;
    // SAFETY: the policy is open and the identifier valid; every right is named by `true`.
    let status = unsafe { LsaRemoveAccountRights(policy.0, sid.0, true, None) };
    authority("LsaRemoveAccountRights", status)
}

/// Keeps `name` off the sign-in screen: its value `0` under [`SIGN_IN_LIST`].
pub fn hide(name: &str) -> Result<(), String> {
    let key = wide(SIGN_IN_LIST);
    let value = wide(name);
    let mut opened = HKEY::default();
    // SAFETY: `key` ends in a NUL; `opened` is a live place for the key, closed below once.
    let code = unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &raw mut opened,
            None,
        )
    };
    if code != WIN32_ERROR(0) {
        return Err(failed("RegCreateKeyExW", code.0));
    }
    // SAFETY: the key is open; `value` ends in a NUL; the data is the four bytes of a `DWORD`.
    let set = unsafe {
        RegSetValueExW(
            opened,
            PCWSTR(value.as_ptr()),
            None,
            REG_DWORD,
            Some(&0_u32.to_le_bytes()),
        )
    };
    // SAFETY: the key was opened above and is closed once, here.
    unsafe {
        let _ = RegCloseKey(opened);
    }
    if set != WIN32_ERROR(0) {
        return Err(failed("RegSetValueExW", set.0));
    }
    Ok(())
}

/// Removes `name`'s value from [`SIGN_IN_LIST`]; one that is not there is not an error.
pub fn unhide(name: &str) -> Result<(), String> {
    let key = wide(SIGN_IN_LIST);
    let value = wide(name);
    // SAFETY: both strings end in a NUL and live until the call returns.
    let code = unsafe {
        RegDeleteKeyValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
        )
    };
    if code != WIN32_ERROR(0) && code != ERROR_FILE_NOT_FOUND {
        return Err(failed("RegDeleteKeyValueW", code.0));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The calls are found and not made: each would change the machine.
    #[test]
    fn the_account_library_has_both_calls() {
        assert!(account_call(s!("NetUserAdd")).is_ok());
        assert!(account_call(s!("NetUserDel")).is_ok());
        assert!(account_call(s!("NoSuchCall")).is_err());
    }
}
