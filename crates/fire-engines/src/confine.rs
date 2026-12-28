// SPDX-License-Identifier: Apache-2.0
//! What a launch asks to be confined by, and — as plain values every system compiles and
//! tests — what each system's mechanism is given for it (spec F10, §10.3).
//!
//! - **Linux:** the kernel's Landlock rules. [`landlock_plan`] says, for the kernel's Landlock
//!   version, what is handled and which rules are added; `os::landlock` makes them and sets
//!   them in the child before its program runs (D-F10-66).
//! - **macOS:** a profile, through `/usr/bin/sandbox-exec`. [`macos_profile`] is its text,
//!   which is Fire's own and fixed: the only values in it are a port, as digits, and the
//!   working folder, through the tool's parameter `FOLDER` (D-F10-67).
//! - **Windows:** an engine's network is a firewall rule the supervisor reads; a step runs at
//!   low integrity (D-F10-68).
//!
//! What was **applied** is a [`Confinement`], returned by the launch: a fact, never what was
//! asked.

use fire_types::confine::{ConfineNote, Confinement, Sandbox, in_order};
use fire_types::service::NetworkUse;

/// What a launch asks to be confined by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confine {
    /// Nothing is asked: a program a test starts for itself.
    Nothing,
    /// An engine's server: kept off the network as its definition says (D-F10-65); its writes
    /// are not confined.
    Engine {
        /// What the definition states. Absent: not stated, which is asked as `none`.
        network: Option<NetworkUse>,
        /// The port it is told to listen on: the one it may bind.
        port: u16,
    },
    /// A recipe's `run` step: no network, and writes inside its working folder only
    /// (D-F04-91).
    Step,
    /// A verified Vulkan device query. Like a step, with access to Linux DRM render nodes.
    GpuProbe,
    /// A tool that builds a Python environment (spec F04, D-F04-164): writes inside its working
    /// folder only, as a step's, and the network, which it fetches the lock's packages from.
    Build,
}

// ── Linux: the Landlock rule set, as a value ─────────────────────────────────

/// The rights Landlock names, as the kernel's interface numbers them
/// (`include/uapi/linux/landlock.h`).
pub mod landlock {
    /// Run a file.
    pub const EXECUTE: u64 = 1 << 0;
    /// Open a file for writing.
    pub const WRITE_FILE: u64 = 1 << 1;
    /// Open a file for reading.
    pub const READ_FILE: u64 = 1 << 2;
    /// List a folder.
    pub const READ_DIR: u64 = 1 << 3;
    /// Remove a folder.
    pub const REMOVE_DIR: u64 = 1 << 4;
    /// Remove a file.
    pub const REMOVE_FILE: u64 = 1 << 5;
    /// Make a character device.
    pub const MAKE_CHAR: u64 = 1 << 6;
    /// Make a folder.
    pub const MAKE_DIR: u64 = 1 << 7;
    /// Make a file.
    pub const MAKE_REG: u64 = 1 << 8;
    /// Make a socket's file.
    pub const MAKE_SOCK: u64 = 1 << 9;
    /// Make a named pipe.
    pub const MAKE_FIFO: u64 = 1 << 10;
    /// Make a block device.
    pub const MAKE_BLOCK: u64 = 1 << 11;
    /// Make a symbolic link.
    pub const MAKE_SYM: u64 = 1 << 12;
    /// Link or rename a file into another folder (version 2).
    pub const REFER: u64 = 1 << 13;
    /// Truncate a file (version 3).
    pub const TRUNCATE: u64 = 1 << 14;
    /// Bind a TCP port (version 4).
    pub const BIND_TCP: u64 = 1 << 0;
    /// Connect to a TCP port (version 4).
    pub const CONNECT_TCP: u64 = 1 << 1;
}

/// What Landlock is given for one launch, for one kernel version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandlockPlan {
    /// The filesystem rights the rule set handles: each is refused unless a rule allows it.
    pub handled_fs: u64,
    /// The network rights the rule set handles.
    pub handled_net: u64,
    /// The rights allowed beneath the working folder. `None`: no rule for it.
    pub folder: Option<u64>,
    /// The rights allowed on `/dev/null`. `None`: no rule for it.
    pub dev_null: Option<u64>,
    /// Only device enumeration may open DRM render nodes for writing.
    pub render_nodes: bool,
    /// The port that may be bound, with the rights allowed on it. `None`: no port rule.
    pub port: Option<(u16, u64)>,
    /// What is applied when every call succeeds.
    pub applied: Confinement,
}

/// The rights that write, for a kernel's Landlock version: every one that changes what the
/// filesystem holds. Reading and running are not among them, so they stay allowed.
pub const fn write_rights(abi: u32) -> u64 {
    use landlock::{
        MAKE_BLOCK, MAKE_CHAR, MAKE_DIR, MAKE_FIFO, MAKE_REG, MAKE_SOCK, MAKE_SYM, REFER,
        REMOVE_DIR, REMOVE_FILE, WRITE_FILE,
    };
    let mut rights = WRITE_FILE
        | REMOVE_DIR
        | REMOVE_FILE
        | MAKE_CHAR
        | MAKE_DIR
        | MAKE_REG
        | MAKE_SOCK
        | MAKE_FIFO
        | MAKE_BLOCK
        | MAKE_SYM;
    if abi >= 2 {
        rights |= REFER;
    }
    if abi >= 3 {
        rights |= landlock::TRUNCATE;
    }
    rights
}

/// The first Landlock version with network rules (Linux 6.7).
pub const NETWORK_ABI: u32 = 4;

/// What Landlock is given for `confine` on a kernel whose Landlock version is `abi` (nought:
/// none). `None`: nothing is applied, and [`landlock_outcome`] says why.
pub fn landlock_plan(abi: u32, confine: Confine) -> Option<LandlockPlan> {
    use landlock::{BIND_TCP, CONNECT_TCP, TRUNCATE, WRITE_FILE};

    if abi == 0 {
        return None;
    }
    let network = abi >= NETWORK_ABI;
    let applied = landlock_outcome(abi, confine);
    match confine {
        Confine::Nothing => None,
        Confine::Step | Confine::GpuProbe | Confine::Build => Some(LandlockPlan {
            handled_fs: write_rights(abi),
            // A build fetches its packages: no network right is handled, so none is refused.
            handled_net: if network && confine != Confine::Build {
                BIND_TCP | CONNECT_TCP
            } else {
                0
            },
            folder: Some(write_rights(abi)),
            dev_null: Some(if abi >= 3 {
                WRITE_FILE | TRUNCATE
            } else {
                WRITE_FILE
            }),
            render_nodes: confine == Confine::GpuProbe,
            port: None,
            applied,
        }),
        Confine::Engine {
            network: use_,
            port,
        } => {
            let listen_only = matches!(use_, None | Some(NetworkUse::None));
            (listen_only && network).then_some(LandlockPlan {
                handled_fs: 0,
                handled_net: BIND_TCP | CONNECT_TCP,
                folder: None,
                dev_null: None,
                render_nodes: false,
                port: Some((port, BIND_TCP)),
                applied,
            })
        }
    }
}

/// What Landlock applies for `confine` on a kernel whose Landlock version is `abi`, when its
/// calls succeed — and, when it applies nothing, why.
pub fn landlock_outcome(abi: u32, confine: Confine) -> Confinement {
    use ConfineNote as N;

    let mut notes = Vec::new();
    let (mut network, mut writes) = (Sandbox::None, Sandbox::None);
    match confine {
        Confine::Nothing => notes.push(N::NotAsked),
        Confine::Build => {
            notes.push(N::NetworkNeeded);
            if abi == 0 {
                notes.push(N::LandlockUnavailable);
            } else {
                writes = Sandbox::Landlock;
            }
        }
        Confine::Step | Confine::GpuProbe => {
            if abi == 0 {
                notes.push(N::LandlockUnavailable);
            } else {
                writes = Sandbox::Landlock;
                if abi >= NETWORK_ABI {
                    network = Sandbox::Landlock;
                    notes.push(N::TcpOnly);
                } else {
                    notes.push(N::LandlockNoNetwork);
                }
            }
        }
        Confine::Engine { network: use_, .. } => {
            notes.push(N::NotAsked);
            match use_ {
                None | Some(NetworkUse::None) => {
                    if use_.is_none() {
                        notes.push(N::NetworkNotStated);
                    }
                    if abi == 0 {
                        notes.push(N::LandlockUnavailable);
                    } else if abi < NETWORK_ABI {
                        notes.push(N::LandlockNoNetwork);
                    } else {
                        network = Sandbox::Landlock;
                        notes.push(N::TcpOnly);
                    }
                }
                Some(NetworkUse::Loopback) => notes.push(N::LoopbackByPort),
                Some(NetworkUse::Any) => notes.push(N::NetworkNeeded),
            }
        }
    }
    Confinement {
        network,
        writes,
        notes: in_order(notes),
        landlock_abi: Some(abi),
    }
}

// ── macOS: the profile, as text ──────────────────────────────────────────────

/// Where macOS's sandbox tool is. It is started by this path and never looked for.
pub const SANDBOX_TOOL: &str = "/usr/bin/sandbox-exec";

/// The sandbox tool's option that takes the profile's text.
pub const SANDBOX_PROFILE: &str = "-p";

/// The sandbox tool's option that gives a parameter of the profile its value.
pub const SANDBOX_DEFINE: &str = "-D";

/// The name of the profile's one parameter: the working folder's real path.
pub const FOLDER_PARAMETER: &str = "FOLDER";

/// The socket through which a program on macOS asks the system to resolve a name: refused,
/// because the system's resolver would then reach the network on the program's behalf.
const RESOLVER_SOCKET: &str = "/private/var/run/mDNSResponder";

/// The profile language's word for the loopback address: the only host besides `*` it takes.
const LOOPBACK: &str = "localhost";

/// The empty device, which a step may write to.
pub(crate) const EMPTY_DEVICE: &str = "/dev/null";

/// The system's per-user temporary and cache folders on macOS, which its own libraries write
/// to on a program's behalf (D-F04-91: "the system's temporary folders the profile names").
const USER_TEMPORARY: &str = "/private/var/folders";

/// The profile a launch is started under on macOS. `None`: nothing is applied, because
/// nothing was asked or the definition says the engine needs the network.
pub fn macos_profile(confine: Confine) -> Option<String> {
    let mut lines = vec!["(version 1)".to_owned(), "(allow default)".to_owned()];
    let refuse_out = [
        "(deny network-outbound (remote ip \"*:*\"))".to_owned(),
        format!(
            "(deny network-outbound (remote unix-socket (path-literal \"{RESOLVER_SOCKET}\")))"
        ),
    ];
    match confine {
        Confine::Nothing
        | Confine::Engine {
            network: Some(NetworkUse::Any),
            ..
        } => return None,
        Confine::Engine {
            network: None | Some(NetworkUse::None),
            port,
        } => {
            lines.extend(refuse_out);
            lines.push("(deny network-bind)".to_owned());
            lines.push(format!(
                "(allow network-bind (local ip \"{LOOPBACK}:{port}\"))"
            ));
        }
        Confine::Engine {
            network: Some(NetworkUse::Loopback),
            ..
        } => {
            lines.push(refuse_out[0].clone());
            lines.push(format!(
                "(allow network-outbound (remote ip \"{LOOPBACK}:*\"))"
            ));
            lines.push(refuse_out[1].clone());
            lines.push("(deny network-bind)".to_owned());
            lines.push(format!("(allow network-bind (local ip \"{LOOPBACK}:*\"))"));
        }
        Confine::Step | Confine::GpuProbe | Confine::Build => {
            lines.push("(deny file-write*)".to_owned());
            lines.push(format!(
                "(allow file-write* (subpath (param \"{FOLDER_PARAMETER}\")) (literal \"{EMPTY_DEVICE}\") (subpath \"{USER_TEMPORARY}\"))"
            ));
            // A build fetches its packages (D-F04-164): its network is left as it is.
            if confine != Confine::Build {
                lines.extend(refuse_out);
                lines.push("(deny network-bind)".to_owned());
            }
        }
    }
    lines.push(String::new());
    Some(lines.join("\n"))
}

/// What a profile applies on macOS, when the tool is there (`tool`) — and, when nothing is
/// applied, why.
pub fn macos_outcome(confine: Confine, tool: bool) -> Confinement {
    use ConfineNote as N;

    let (network, writes, mut notes) = match confine {
        Confine::Nothing => (Sandbox::None, Sandbox::None, vec![N::NotAsked]),
        Confine::Step | Confine::GpuProbe => (Sandbox::Profile, Sandbox::Profile, vec![]),
        Confine::Build => (Sandbox::None, Sandbox::Profile, vec![N::NetworkNeeded]),
        Confine::Engine { network: use_, .. } => match use_ {
            Some(NetworkUse::Any) => (
                Sandbox::None,
                Sandbox::None,
                vec![N::NotAsked, N::NetworkNeeded],
            ),
            None => (
                Sandbox::Profile,
                Sandbox::None,
                vec![N::NotAsked, N::NetworkNotStated],
            ),
            Some(_) => (Sandbox::Profile, Sandbox::None, vec![N::NotAsked]),
        },
    };
    if !tool && macos_profile(confine).is_some() {
        notes.push(N::SandboxToolMissing);
        return Confinement::none(in_order(notes));
    }
    Confinement {
        network,
        writes,
        notes: in_order(notes),
        landlock_abi: None,
    }
}

// ── Windows ──────────────────────────────────────────────────────────────────

/// What the launcher applies on Windows (spec F10, D-F10-68). An engine's network is not the
/// launcher's to confine: a firewall rule is, which the supervisor reads at the start and
/// says; until it has, the engine is said to have none. A step runs at low integrity.
pub fn windows_outcome(confine: Confine) -> Confinement {
    use fire_types::confine::{Launched, expected};
    use fire_types::profile::OsFamily;

    match confine {
        Confine::Nothing => Confinement::none(vec![ConfineNote::NotAsked]),
        Confine::Engine { network, .. } => {
            expected(OsFamily::Windows, Launched::Engine, network, false)
        }
        Confine::Step | Confine::GpuProbe => {
            expected(OsFamily::Windows, Launched::Step, None, false)
        }
        Confine::Build => expected(OsFamily::Windows, Launched::Build, None, false),
    }
}

/// The access list Fire gives a folder of its own on Windows, in the system's description
/// language: `user` (the identifier of the account Fire runs as), SYSTEM and the Administrators
/// group have full control, inherited by everything made below it, and nothing is inherited
/// from above (spec F10, D-F10-86; F01, D-F01-36). Nobody is given more than the account's own
/// profile folder gives them, and full control is what lets the account label the folder low
/// on any volume that keeps access lists.
pub fn own_list(user: &str) -> String {
    format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)")
}

/// What a step's working folder lacks for its program to be confined in it (spec F10,
/// D-F10-87). Only Windows asks anything of the folder: a step runs at low integrity there, and
/// that confines its writes only once its folder carries the low label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderLack {
    /// The folder's volume keeps no access lists (it is not NTFS), so no label can be set.
    NoAccessLists,
    /// The account may not change the folder's access list: it is not the folder's owner, or
    /// the folder withholds that right from its owner.
    ChangeAccess,
    /// The account may not set the folder's label, even under the access list Fire gave it.
    SetLabel,
}

impl FolderLack {
    /// The lack as it is written down.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoAccessLists => "no_access_lists",
            Self::ChangeAccess => "change_access",
            Self::SetLabel => "set_label",
        }
    }

    /// What was found, in a sentence a person can act on.
    pub const fn fact(self) -> &'static str {
        match self {
            Self::NoAccessLists => {
                "its volume keeps no access lists (it is not NTFS), so it cannot be labelled low"
            }
            Self::ChangeAccess => {
                "this account may not change its access list (the right WRITE_DAC): the account \
                 is not the folder's owner, or the folder withholds that right from its owner"
            }
            Self::SetLabel => {
                "this account may not set its integrity label (the right WRITE_OWNER), even \
                 under the access list Fire gave it"
            }
        }
    }

    /// What makes it work.
    pub const fn fix(self) -> &'static str {
        match self {
            Self::NoAccessLists => "put the state root on an NTFS volume (`--state-dir`)",
            Self::ChangeAccess | Self::SetLabel => {
                "put the state root in a folder this account creates and owns, or give the \
                 account full control of the state root (`--state-dir`)"
            }
        }
    }
}

/// What the system-call module reports when a step's folder lacks something, carried to the
/// launcher inside the creation's error, which turns it into
/// [`crate::LaunchError::Unconfinable`].
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("{}", .lack.fact())]
pub struct Lacking {
    /// What the folder lacks.
    pub lack: FolderLack,
    /// The system's own error code, where it gave one.
    pub system: Option<i32>,
}

/// A state root's access list on Windows, given when `fire state init` creates the root's
/// folder (spec F01, D-F01-36): [`own_list`], set before anything is written in it. On a
/// volume that keeps no access lists nothing is set, and the root works without it — a step
/// there is refused with [`FolderLack::NoAccessLists`]. A user root is not checked: one that
/// existed before keeps the list it has (a step's folder carries its own, D-F10-86).
#[cfg(windows)]
#[derive(Debug, Clone, Copy, Default)]
pub struct UserRootAccess;

#[cfg(windows)]
impl fire_state::AccessGuard for UserRootAccess {
    fn make(&self, root: &std::path::Path) -> fire_state::Result<()> {
        if crate::os::windows::keeps_access_lists(root) == Some(false) {
            return Ok(());
        }
        crate::os::windows::give_own_list(root)
            .map_err(|error| fire_state::StateError::io("restrict", root, error))
    }

    fn check(&self, _root: &std::path::Path) -> fire_state::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::landlock::*;
    use super::*;
    use ConfineNote as N;

    #[test]
    fn only_a_gpu_probe_adds_render_nodes_to_the_step_rules() {
        for abi in 1..=7 {
            let mut probe = landlock_plan(abi, Confine::GpuProbe).unwrap();
            assert!(probe.render_nodes);
            probe.render_nodes = false;
            assert_eq!(Some(probe), landlock_plan(abi, Confine::Step));
            assert!(!landlock_plan(abi, Confine::Build).unwrap().render_nodes);
        }
        assert!(!landlock_plan(4, ENGINE).unwrap().render_nodes);
        assert!(landlock_plan(0, Confine::GpuProbe).is_none());
    }

    const ENGINE: Confine = Confine::Engine {
        network: Some(NetworkUse::None),
        port: 41234,
    };

    /// D-F10-86 and D-F10-87, the half every system runs: the list a folder of Fire's own is
    /// given names the account, SYSTEM and the Administrators group and nobody else, and each
    /// lack of a step's folder says the right that is missing and the fix.
    #[test]
    fn a_folder_of_fires_own_has_three_principals_and_each_lack_its_fix() {
        assert_eq!(
            own_list("S-1-5-21-1-2-3-1001"),
            "D:P(A;OICI;FA;;;S-1-5-21-1-2-3-1001)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
        );
        let lacks = [
            FolderLack::NoAccessLists,
            FolderLack::ChangeAccess,
            FolderLack::SetLabel,
        ];
        let words: std::collections::BTreeSet<&str> =
            lacks.iter().map(|lack| lack.as_str()).collect();
        assert_eq!(words.len(), lacks.len());
        assert!(FolderLack::NoAccessLists.fact().contains("NTFS"));
        assert!(FolderLack::ChangeAccess.fact().contains("WRITE_DAC"));
        assert!(FolderLack::SetLabel.fact().contains("WRITE_OWNER"));
        for lack in lacks {
            assert!(lack.fix().contains("--state-dir"), "{lack:?}");
        }
    }

    /// A-F10-27, the half every system runs: the rule set for each version.
    #[test]
    fn the_landlock_rule_set_follows_the_kernels_version() {
        // No Landlock: nothing is applied, and that is said.
        for confine in [Confine::Step, ENGINE] {
            assert_eq!(landlock_plan(0, confine), None);
            assert!(
                landlock_outcome(0, confine)
                    .notes
                    .contains(&N::LandlockUnavailable)
            );
        }

        // A step: every right that writes is handled, allowed beneath its folder and on the
        // empty device only; from version 4, TCP is handled with no rule at all.
        for abi in 1..=6 {
            let plan = landlock_plan(abi, Confine::Step).unwrap();
            assert_eq!(plan.handled_fs, write_rights(abi));
            assert_eq!(plan.folder, Some(write_rights(abi)));
            assert_eq!(
                plan.handled_fs & (READ_FILE | READ_DIR | EXECUTE),
                0,
                "reads stay"
            );
            assert_eq!(plan.port, None);
            assert_eq!(plan.applied.writes, Sandbox::Landlock);
            assert_eq!(plan.applied.landlock_abi, Some(abi));
            if abi >= 4 {
                assert_eq!(plan.handled_net, BIND_TCP | CONNECT_TCP);
                assert_eq!(plan.applied.network, Sandbox::Landlock);
                assert_eq!(plan.applied.notes, vec![N::TcpOnly]);
            } else {
                assert_eq!(plan.handled_net, 0);
                assert_eq!(plan.applied.network, Sandbox::None);
                assert_eq!(plan.applied.notes, vec![N::LandlockNoNetwork]);
            }
        }
        assert_eq!(write_rights(1) & (REFER | TRUNCATE), 0);
        assert_eq!(write_rights(2) & REFER, REFER);
        assert_eq!(write_rights(3) & TRUNCATE, TRUNCATE);
        assert_eq!(
            landlock_plan(2, Confine::Step).unwrap().dev_null,
            Some(WRITE_FILE)
        );
        assert_eq!(
            landlock_plan(3, Confine::Step).unwrap().dev_null,
            Some(WRITE_FILE | TRUNCATE)
        );

        // An engine that states `none`, or nothing: TCP handled, one rule — binding its port.
        for network in [None, Some(NetworkUse::None)] {
            let engine = Confine::Engine {
                network,
                port: 41234,
            };
            for abi in 1..4 {
                assert_eq!(landlock_plan(abi, engine), None);
                assert!(
                    landlock_outcome(abi, engine)
                        .notes
                        .contains(&N::LandlockNoNetwork)
                );
            }
            let plan = landlock_plan(4, engine).unwrap();
            assert_eq!(
                (plan.handled_fs, plan.folder, plan.dev_null),
                (0, None, None)
            );
            assert_eq!(plan.handled_net, BIND_TCP | CONNECT_TCP);
            assert_eq!(plan.port, Some((41234, BIND_TCP)));
            assert_eq!(plan.applied.network, Sandbox::Landlock);
            assert_eq!(plan.applied.writes, Sandbox::None);
            assert!(plan.applied.notes.contains(&N::TcpOnly));
            assert!(plan.applied.notes.contains(&N::NotAsked));
            assert_eq!(
                plan.applied.notes.contains(&N::NetworkNotStated),
                network.is_none()
            );
        }

        // `loopback` and `any`: nothing, each said.
        for (network, why) in [
            (NetworkUse::Loopback, N::LoopbackByPort),
            (NetworkUse::Any, N::NetworkNeeded),
        ] {
            let engine = Confine::Engine {
                network: Some(network),
                port: 41234,
            };
            assert_eq!(landlock_plan(6, engine), None);
            let outcome = landlock_outcome(6, engine);
            assert_eq!(outcome.network, Sandbox::None);
            assert!(outcome.notes.contains(&why));
        }
        assert_eq!(landlock_plan(6, Confine::Nothing), None);
    }

    /// A-F10-28: the profiles as text.
    #[test]
    fn the_macos_profiles_are_fixed_text_with_a_port_and_a_parameter() {
        let engine = macos_profile(ENGINE).unwrap();
        assert_eq!(
            engine,
            "(version 1)\n\
             (allow default)\n\
             (deny network-outbound (remote ip \"*:*\"))\n\
             (deny network-outbound (remote unix-socket (path-literal \"/private/var/run/mDNSResponder\")))\n\
             (deny network-bind)\n\
             (allow network-bind (local ip \"localhost:41234\"))\n"
        );
        assert_eq!(
            macos_profile(Confine::Engine {
                network: None,
                port: 41234
            }),
            Some(engine)
        );

        let loopback = macos_profile(Confine::Engine {
            network: Some(NetworkUse::Loopback),
            port: 41234,
        })
        .unwrap();
        assert!(loopback.contains("(allow network-outbound (remote ip \"localhost:*\"))"));
        assert!(loopback.contains("(allow network-bind (local ip \"localhost:*\"))"));
        // The allowance comes after the refusal it narrows: the last rule that matches wins.
        assert!(
            loopback.find("(deny network-outbound (remote ip").unwrap()
                < loopback.find("(allow network-outbound").unwrap()
        );

        let step = macos_profile(Confine::Step).unwrap();
        assert!(step.contains("(deny file-write*)"));
        assert!(step.contains(
            "(allow file-write* (subpath (param \"FOLDER\")) (literal \"/dev/null\") (subpath \"/private/var/folders\"))"
        ));
        assert!(step.contains("(deny network-outbound (remote ip \"*:*\"))"));
        assert!(step.contains("(deny network-bind)\n"));
        assert!(
            !step.contains("allow network"),
            "a step binds and connects nothing"
        );

        // Nothing but Fire's words, a port's digits and the parameter's name: no folder's
        // path, no recipe's value.
        for profile in [macos_profile(ENGINE).unwrap(), loopback, step] {
            assert!(!profile.contains('\\'));
            for line in profile.lines() {
                assert!(line.is_empty() || (line.starts_with('(') && line.ends_with(')')));
            }
        }
        assert_eq!(
            macos_profile(Confine::Engine {
                network: Some(NetworkUse::Any),
                port: 41234
            }),
            None
        );
        assert_eq!(macos_profile(Confine::Nothing), None);
    }

    #[test]
    fn without_the_tool_nothing_is_confined_and_that_is_said() {
        let with = macos_outcome(Confine::Step, true);
        assert_eq!(
            (with.network, with.writes),
            (Sandbox::Profile, Sandbox::Profile)
        );
        let without = macos_outcome(Confine::Step, false);
        assert_eq!(
            (without.network, without.writes),
            (Sandbox::None, Sandbox::None)
        );
        assert_eq!(without.notes, vec![N::SandboxToolMissing]);
        let engine = macos_outcome(ENGINE, true);
        assert_eq!(
            (engine.network, engine.writes),
            (Sandbox::Profile, Sandbox::None)
        );
        assert!(
            macos_outcome(ENGINE, false)
                .notes
                .contains(&N::SandboxToolMissing)
        );
        let open = macos_outcome(
            Confine::Engine {
                network: Some(NetworkUse::Any),
                port: 1,
            },
            false,
        );
        assert_eq!(
            open.notes,
            vec![N::NotAsked, N::NetworkNeeded],
            "no tool was needed"
        );
    }

    /// Spec F04, D-F04-164 (A-F04-76): a tool that builds an environment is confined in its
    /// writes as a step is, on every system, and its network is left open and said to be.
    #[test]
    fn a_build_writes_as_a_step_and_reaches_the_network() {
        for abi in 1..=6 {
            let build = landlock_plan(abi, Confine::Build).unwrap();
            let step = landlock_plan(abi, Confine::Step).unwrap();
            assert_eq!(build.handled_fs, step.handled_fs);
            assert_eq!(build.folder, step.folder);
            assert_eq!(build.dev_null, step.dev_null);
            assert_eq!(build.handled_net, 0, "no network right is handled");
            assert_eq!(build.port, None);
            assert_eq!(build.applied.writes, Sandbox::Landlock);
            assert_eq!(build.applied.network, Sandbox::None);
            assert_eq!(build.applied.notes, vec![N::NetworkNeeded]);
        }
        assert_eq!(landlock_plan(0, Confine::Build), None);
        assert!(
            landlock_outcome(0, Confine::Build)
                .notes
                .contains(&N::LandlockUnavailable)
        );

        let profile = macos_profile(Confine::Build).unwrap();
        assert!(profile.contains("(deny file-write*)"));
        assert!(profile.contains("(subpath (param \"FOLDER\"))"));
        assert!(!profile.contains("network"), "its network is left as it is");
        let outcome = macos_outcome(Confine::Build, true);
        assert_eq!(
            (outcome.network, outcome.writes),
            (Sandbox::None, Sandbox::Profile)
        );
        assert_eq!(outcome.notes, vec![N::NetworkNeeded]);
        assert!(
            macos_outcome(Confine::Build, false)
                .notes
                .contains(&N::SandboxToolMissing)
        );

        let windows = windows_outcome(Confine::Build);
        assert_eq!(windows.writes, Sandbox::LowIntegrity);
        assert_eq!(windows.network, Sandbox::None);
        assert!(windows.notes.contains(&N::NetworkNeeded));
    }
}
