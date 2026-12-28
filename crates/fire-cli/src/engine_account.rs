// SPDX-License-Identifier: Apache-2.0
//! The calls that make and remove the engines' account (spec F19, D-F19-61): the system's tools,
//! by absolute path, with fixed arguments. They are data, tested on every system; `machine.rs`
//! runs them through the update crate's runner, or the machine's stand-in records them.

use fire_engines::account::{LINUX_NAME, MACOS_NAME, Standing, WINDOWS_NAME};
use fire_engines::env::System;
use fire_helper::engine_account as windows;

/// The first and last id a macOS account of Fire's may take (D-F19-61).
pub(crate) const MACOS_IDS: (u32, u32) = (200, 399);

/// A call of one of the system's tools, by absolute path, with fixed arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Call {
    /// The tool.
    pub(crate) program: &'static str,
    /// Its arguments, element for element.
    pub(crate) args: Vec<String>,
}

impl Call {
    fn new(program: &'static str, args: &[&str]) -> Self {
        Self {
            program,
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        }
    }
}

/// `dscl` on macOS.
pub(crate) const DSCL: &str = "/usr/bin/dscl";

/// The groups whose members are administrators on Linux and macOS (D-F19-73).
pub(crate) const ADMINISTRATOR_GROUPS: [&str; 4] = ["root", "sudo", "wheel", "admin"];

/// The shells with which an account cannot sign in (D-F19-73).
pub(crate) const NO_SIGN_IN: [&str; 4] = [
    "/usr/sbin/nologin",
    "/sbin/nologin",
    "/usr/bin/false",
    "/bin/false",
];

/// Why an account of the engines' name may not be adopted on `system` (D-F19-73): each thing it
/// may do that an engine must not. Empty: an ordinary account, which is used as it is.
pub(crate) fn too_much(standing: &Standing, system: System) -> Vec<String> {
    let mut why = Vec::new();
    if system == System::Windows {
        if standing.administrator {
            why.push("it is a member of the Administrators group".to_owned());
        }
        return why;
    }
    if standing.uid == 0 {
        why.push("its user id is 0".to_owned());
    }
    for group in &standing.groups {
        if ADMINISTRATOR_GROUPS.contains(&group.as_str()) {
            why.push(format!("it is a member of {group}"));
        }
    }
    match standing.shell.as_deref() {
        Some(shell) if NO_SIGN_IN.contains(&shell) => {}
        Some("") | None => why.push("its shell is the system's default, which signs in".to_owned()),
        Some(shell) => why.push(format!("its shell, {shell}, signs in")),
    }
    why
}

/// The calls that make the account on `system` (D-F19-61, D-F19-66). `id` is the macOS account's
/// user and group id, from [`macos_free_id`]; Linux's tool chooses its own, and is given
/// `groups`, the card's device groups the machine has, to put the account in (D-F19-74).
/// Windows' are its own interfaces, which fire-helper calls with the same values; the password
/// is never named.
pub(crate) fn make_calls(system: System, id: u32, groups: &[&str]) -> Vec<Call> {
    match system {
        System::Linux => {
            let joined = groups.join(",");
            let mut args = vec!["--system", "--user-group"];
            if !groups.is_empty() {
                args.extend(["--groups", &joined]);
            }
            args.extend([
                "--no-create-home",
                "--home-dir",
                "/nonexistent",
                "--shell",
                "/usr/sbin/nologin",
                LINUX_NAME,
            ]);
            vec![Call::new("/usr/sbin/useradd", &args)]
        }
        System::Macos => {
            let id = id.to_string();
            let group = format!("/Groups/{MACOS_NAME}");
            let user = format!("/Users/{MACOS_NAME}");
            let set = |record: &str, key: &str, value: &str| {
                Call::new(DSCL, &[".", "-create", record, key, value])
            };
            vec![
                Call::new(DSCL, &[".", "-create", &group]),
                set(&group, "PrimaryGroupID", &id),
                set(&group, "Password", "*"),
                Call::new(DSCL, &[".", "-create", &user]),
                set(&user, "UniqueID", &id),
                set(&user, "PrimaryGroupID", &id),
                set(&user, "UserShell", "/usr/bin/false"),
                set(&user, "NFSHomeDirectory", "/var/empty"),
                set(&user, "IsHidden", "1"),
                set(&user, "Password", "*"),
            ]
        }
        System::Windows => {
            let mut rights = vec![WINDOWS_NAME];
            rights.extend(windows::RIGHTS);
            let password = format!(
                "password=<{} characters of the system's generator, never kept>",
                windows::PASSWORD_CHARACTERS
            );
            vec![
                Call::new(
                    NET_USER_ADD,
                    &[
                        "level=1",
                        WINDOWS_NAME,
                        &password,
                        "priv=USER_PRIV_USER",
                        &format!("flags={}", windows::FLAGS.join("|")),
                        &format!("comment={}", windows::COMMENT),
                    ],
                ),
                Call::new("LsaAddAccountRights", &rights),
                Call::new(
                    "RegSetValueExW",
                    &[
                        &format!(r"HKLM\{}", windows::SIGN_IN_LIST),
                        WINDOWS_NAME,
                        "REG_DWORD",
                        "0",
                    ],
                ),
            ]
        }
    }
}

/// The interface that makes a Windows account, the first of the calls.
pub(crate) const NET_USER_ADD: &str = "NetUserAdd";

/// The calls that remove the account on `system`: Linux's tool takes its group with it; on macOS
/// the user first, then the group; on Windows its rights, its sign-in value, then the user.
pub(crate) fn remove_calls(system: System) -> Vec<Call> {
    match system {
        System::Linux => vec![Call::new("/usr/sbin/userdel", &[LINUX_NAME])],
        System::Macos => vec![
            Call::new(DSCL, &[".", "-delete", &format!("/Users/{MACOS_NAME}")]),
            Call::new(DSCL, &[".", "-delete", &format!("/Groups/{MACOS_NAME}")]),
        ],
        System::Windows => vec![
            Call::new("LsaRemoveAccountRights", &[WINDOWS_NAME, "all"]),
            Call::new(
                "RegDeleteKeyValueW",
                &[&format!(r"HKLM\{}", windows::SIGN_IN_LIST), WINDOWS_NAME],
            ),
            Call::new("NetUserDel", &[WINDOWS_NAME]),
        ],
    }
}

/// How a person removes the account by hand, when the system refused (D-F19-61, D-F19-66).
pub(crate) fn by_hand(system: System) -> String {
    match system {
        System::Windows => format!("net user {WINDOWS_NAME} /delete"),
        _ => remove_calls(system)
            .iter()
            .map(|call| format!("{} {}", call.program, call.args.join(" ")))
            .collect::<Vec<_>>()
            .join("; "),
    }
}

/// The calls that list the ids macOS has given: users, then groups.
// Windows makes its account through its own interfaces, with no list to read.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn macos_list_calls() -> [Call; 2] {
    [
        Call::new(DSCL, &[".", "-list", "/Users", "UniqueID"]),
        Call::new(DSCL, &[".", "-list", "/Groups", "PrimaryGroupID"]),
    ]
}

/// The ids a `dscl . -list <records> <key>` lists: each line a name, spaces, and a number. A line
/// that does not end in a number is not an id.
// Windows makes its account through its own interfaces, with no list to read.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn listed_ids(text: &str) -> Vec<i64> {
    text.lines()
        .filter_map(|line| line.split_whitespace().last()?.parse().ok())
        .collect()
}

/// The first id from 200 to 399 that neither list holds (D-F19-61). `None`: every one is taken.
// Windows makes its account through its own interfaces, with no list to read.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn macos_free_id(users: &str, groups: &str) -> Option<u32> {
    let taken: Vec<i64> = listed_ids(users)
        .into_iter()
        .chain(listed_ids(groups))
        .collect();
    (MACOS_IDS.0..=MACOS_IDS.1).find(|id| !taken.contains(&i64::from(*id)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A-F19-25, the half of data: the calls that make and remove the account per system.
    #[test]
    fn the_account_is_made_and_removed_by_the_systems_tools_with_fixed_arguments() {
        let linux = make_calls(System::Linux, 0, &[]);
        assert_eq!(linux.len(), 1);
        assert_eq!(linux[0].program, "/usr/sbin/useradd");
        assert_eq!(
            linux[0].args,
            [
                "--system",
                "--user-group",
                "--no-create-home",
                "--home-dir",
                "/nonexistent",
                "--shell",
                "/usr/sbin/nologin",
                "ever-fire"
            ]
        );
        assert_eq!(
            remove_calls(System::Linux),
            vec![Call::new("/usr/sbin/userdel", &["ever-fire"])]
        );
        // A-F19-36 (D-F19-74): the card's device groups the machine has, after the account's
        // own group; without any, no option at all.
        let both = make_calls(System::Linux, 0, &["render", "video"]);
        assert_eq!(
            both[0].args[..4],
            ["--system", "--user-group", "--groups", "render,video"]
        );
        assert_eq!(both[0].args.last().map(String::as_str), Some("ever-fire"));
        let one = make_calls(System::Linux, 0, &["video"]);
        assert_eq!(one[0].args[2..4], ["--groups", "video"]);
        assert!(!linux[0].args.iter().any(|arg| arg == "--groups"));

        let mac = make_calls(System::Macos, 299, &["render"]);
        assert!(mac.iter().all(|call| call.program == DSCL));
        let lines: Vec<String> = mac.iter().map(|call| call.args.join(" ")).collect();
        assert_eq!(lines[0], ". -create /Groups/_everfire");
        assert!(lines.contains(&". -create /Groups/_everfire PrimaryGroupID 299".to_owned()));
        assert!(lines.contains(&". -create /Users/_everfire UniqueID 299".to_owned()));
        assert!(lines.contains(&". -create /Users/_everfire UserShell /usr/bin/false".to_owned()));
        assert!(lines.contains(&". -create /Users/_everfire IsHidden 1".to_owned()));
        // The group before the user that names it.
        let group = lines
            .iter()
            .position(|line| line == ". -create /Groups/_everfire")
            .unwrap();
        let user = lines
            .iter()
            .position(|line| line == ". -create /Users/_everfire")
            .unwrap();
        assert!(group < user);
        let removed: Vec<String> = remove_calls(System::Macos)
            .iter()
            .map(|call| call.args.join(" "))
            .collect();
        assert_eq!(
            removed,
            [". -delete /Users/_everfire", ". -delete /Groups/_everfire"]
        );
    }

    /// A-F19-35 (D-F19-73): an account of the engines' name already there is adopted only when
    /// it is ordinary — per system, every way it may be more is named.
    #[test]
    fn an_account_already_there_is_adopted_only_when_it_is_ordinary() {
        let ordinary = Standing {
            uid: 998,
            groups: vec!["ever-fire".to_owned()],
            shell: Some("/usr/sbin/nologin".to_owned()),
            administrator: false,
        };
        for system in [System::Linux, System::Macos, System::Windows] {
            assert_eq!(
                too_much(&ordinary, system),
                Vec::<String>::new(),
                "{system:?}"
            );
        }
        let root = Standing {
            uid: 0,
            groups: vec!["root".to_owned(), "sudo".to_owned()],
            shell: Some("/bin/bash".to_owned()),
            ..ordinary.clone()
        };
        assert_eq!(
            too_much(&root, System::Linux),
            [
                "its user id is 0",
                "it is a member of root",
                "it is a member of sudo",
                "its shell, /bin/bash, signs in"
            ]
        );
        let admin = Standing {
            groups: vec!["staff".to_owned(), "admin".to_owned()],
            shell: Some(String::new()),
            ..ordinary.clone()
        };
        assert_eq!(
            too_much(&admin, System::Macos),
            [
                "it is a member of admin",
                "its shell is the system's default, which signs in"
            ]
        );
        let wheel = Standing {
            groups: vec!["wheel".to_owned()],
            ..ordinary.clone()
        };
        assert_eq!(too_much(&wheel, System::Linux), ["it is a member of wheel"]);
        // Windows reads its own: the Administrators group, and nothing of a shell or an id.
        let administrator = Standing {
            administrator: true,
            ..Standing::default()
        };
        assert_eq!(
            too_much(&administrator, System::Windows),
            ["it is a member of the Administrators group"]
        );
        assert_eq!(
            too_much(&Standing::default(), System::Windows),
            Vec::<String>::new()
        );
    }

    /// A-F19-28 (D-F19-66): Windows' calls — the user at level 1 with its privilege, flags and
    /// comment; the batch logon and the three denials; the sign-in value; and the removal,
    /// rights first, the user last. The password is never named.
    #[test]
    fn windows_account_is_made_and_removed_by_the_systems_interfaces() {
        let made = make_calls(System::Windows, 0, &[]);
        let programs: Vec<&str> = made.iter().map(|call| call.program).collect();
        assert_eq!(
            programs,
            [NET_USER_ADD, "LsaAddAccountRights", "RegSetValueExW"]
        );
        let user = made[0].args.join(" ");
        assert!(
            user.starts_with("level=1 EverFireEngine password=<32 characters"),
            "{user}"
        );
        assert!(user.contains("priv=USER_PRIV_USER"), "{user}");
        assert!(
            user.contains("flags=UF_SCRIPT|UF_DONT_EXPIRE_PASSWD|UF_PASSWD_CANT_CHANGE"),
            "{user}"
        );
        assert_eq!(
            made[1].args,
            [
                "EverFireEngine",
                "SeBatchLogonRight",
                "SeDenyInteractiveLogonRight",
                "SeDenyRemoteInteractiveLogonRight",
                "SeDenyNetworkLogonRight"
            ]
        );
        assert_eq!(
            made[2].args,
            [
                r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon\SpecialAccounts\UserList",
                "EverFireEngine",
                "REG_DWORD",
                "0"
            ]
        );
        let removed: Vec<&str> = remove_calls(System::Windows)
            .iter()
            .map(|call| call.program)
            .collect();
        assert_eq!(
            removed,
            ["LsaRemoveAccountRights", "RegDeleteKeyValueW", "NetUserDel"]
        );
        assert_eq!(by_hand(System::Windows), "net user EverFireEngine /delete");
        assert_eq!(by_hand(System::Linux), "/usr/sbin/userdel ever-fire");
    }

    /// A-F19-25: `dscl`'s lists read on text, and the first id free in both chosen.
    #[test]
    fn the_first_id_neither_macos_list_holds_is_chosen() {
        let users = "_amavisd                 83\n_appleevents             55\nroot                     0\n\
                     _everold                 200\nsomeone                  501\nnobody                   -2\n";
        let groups = "_amavisd                 83\nwheel                    0\n_spare                   201\n";
        assert_eq!(listed_ids(users), [83, 55, 0, 200, 501, -2]);
        assert_eq!(macos_free_id(users, groups), Some(202));
        assert_eq!(macos_free_id("", ""), Some(200));
        let full = (200..=399).fold(String::new(), |mut full, id| {
            full.push_str("x ");
            full.push_str(&id.to_string());
            full.push('\n');
            full
        });
        assert_eq!(macos_free_id(&full, ""), None);
        assert_eq!(macos_free_id("a line without a number\n", ""), Some(200));
    }
}
