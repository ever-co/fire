// SPDX-License-Identifier: Apache-2.0
//! The engines' account on Windows (spec F19, D-F19-66): what `fire install --scope system`
//! makes and `fire uninstall --scope system` removes, as an administrator.
//!
//! The constants and the password's shape are data, read on every system: fire-cli renders the
//! calls from them for the machine's stand-in, so what is recorded is what the real acts are
//! given. The acts themselves are Windows' own interfaces (`NetUserAdd`, `LsaAddAccountRights`,
//! the registry), compiled for both Windows targets and **run by nothing on the build machine**:
//! each changes the machine.

/// What the account's record says it is for.
pub const COMMENT: &str =
    "Ever Fire: the account engines run as when Fire runs for the whole machine";

/// The right the account is given — the batch logon its engines are started with (D-F19-68) —
/// and the three sign-ins it is denied: at the computer, from afar, and over the network.
pub const RIGHTS: [&str; 4] = [
    "SeBatchLogonRight",
    "SeDenyInteractiveLogonRight",
    "SeDenyRemoteInteractiveLogonRight",
    "SeDenyNetworkLogonRight",
];

/// The key whose value of the account's name, `0`, keeps it off the sign-in screen.
pub const SIGN_IN_LIST: &str =
    r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon\SpecialAccounts\UserList";

/// The flags of the account's record, by the system's names: no logon script is run, the
/// password never expires and cannot be changed by the account.
pub const FLAGS: [&str; 3] = [
    "UF_SCRIPT",
    "UF_DONT_EXPIRE_PASSWD",
    "UF_PASSWD_CANT_CHANGE",
];

/// How long the password is, in characters.
pub const PASSWORD_CHARACTERS: usize = 32;

/// The four kinds of character the system's complexity rule counts.
const KINDS: [&[u8]; 4] = [
    b"ABCDEFGHJKLMNPQRSTUVWXYZ",
    b"abcdefghijkmnopqrstuvwxyz",
    b"23456789",
    b"!#%+-.:=?@_~",
];

/// A password made from `bytes` of the system's generator, one character a byte: the first four
/// one of each kind, the rest of any kind. It is handed to the call that makes the account and
/// never kept: nobody signs in with it, and the logon of D-F19-68 needs none.
pub fn password_from(bytes: &[u8; PASSWORD_CHARACTERS]) -> String {
    let every: Vec<u8> = KINDS.concat();
    bytes
        .iter()
        .enumerate()
        .map(|(at, byte)| {
            let from = KINDS.get(at).copied().unwrap_or(&every);
            char::from(from[usize::from(*byte) % from.len()])
        })
        .collect()
}

#[cfg(windows)]
pub use crate::sys::engine_account::{
    add_rights, add_user, delete_user, hide, new_password, remove_rights, unhide,
};

#[cfg(test)]
mod tests {
    use super::*;

    /// A-F19-28: a password has its length, each kind the complexity rule counts, and never the
    /// account's name.
    #[test]
    fn a_password_has_each_kind_and_its_length() {
        let spread: [u8; 32] = std::array::from_fn(|at| u8::try_from(at * 7).unwrap_or(0));
        for bytes in [[0_u8; 32], [255_u8; 32], spread] {
            let password = password_from(&bytes);
            assert_eq!(password.chars().count(), PASSWORD_CHARACTERS);
            for kind in KINDS {
                assert!(
                    password.bytes().any(|byte| kind.contains(&byte)),
                    "{password}"
                );
            }
            assert!(!password.contains("EverFireEngine"));
            assert!(password.is_ascii() && !password.contains(' '));
        }
        assert_eq!(RIGHTS[0], "SeBatchLogonRight");
    }
}
