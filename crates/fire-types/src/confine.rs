// SPDX-License-Identifier: Apache-2.0
//! How a process Fire started is confined: what keeps an engine off the network and a `run`
//! step's writes in its folder (spec F10, §10.3; spec F04, D-F04-91 and D-F04-92).
//!
//! [`Confinement`] is a **fact**: what the launcher applied to one process, never what was
//! asked of it. [`expected`] is the one reading of what each system applies, which the review
//! of a plan shows before anything is started (D-F10-71); a real start may then find less —
//! an old kernel, a missing tool, a rule that is not in place — and says so in its notes.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::profile::OsFamily;
use crate::service::NetworkUse;

/// What keeps a process in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sandbox {
    /// The kernel's Landlock rules, set in the process before its program ran (Linux).
    Landlock,
    /// A sandbox profile the process was started under (macOS).
    Profile,
    /// A rule of the system's firewall that blocks the program's outgoing connections
    /// (Windows).
    Firewall,
    /// The process runs at low integrity, so it may write only where a low process may
    /// (Windows).
    LowIntegrity,
    /// Nothing: the notes say why.
    None,
}

impl Sandbox {
    /// The word as it is written.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Landlock => "landlock",
            Self::Profile => "profile",
            Self::Firewall => "firewall",
            Self::LowIntegrity => "low_integrity",
            Self::None => "none",
        }
    }
}

/// What is less than whole about a confinement, said. The list is closed (spec F10, D-F10-70).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConfineNote {
    /// This was not asked: an engine's writes are not confined.
    NotAsked,
    /// The definition states `network: any`: its processes need the network.
    NetworkNeeded,
    /// The definition does not state `network`. Linux and macOS ask for `none`; Windows adds no
    /// firewall rule for it.
    NetworkNotStated,
    /// The definition states `network: loopback`, and the kernel's rules name ports and not
    /// addresses, so "to the loopback address only" cannot be said (Linux).
    LoopbackByPort,
    /// The definition states `network: loopback`, and that the firewall leaves loopback
    /// traffic alone is not yet shown on a machine, so no rule is added (Windows).
    LoopbackUnproven,
    /// The kernel offers no Landlock — older than 5.13, or switched off — so nothing is
    /// confined.
    LandlockUnavailable,
    /// The kernel's Landlock has no network rules (a version before 4, a kernel before 6.7), so
    /// the network is not confined.
    LandlockNoNetwork,
    /// Landlock's network rules cover TCP; UDP and other protocols are not confined.
    TcpOnly,
    /// `/usr/bin/sandbox-exec` is not on this machine, so nothing is confined (macOS).
    SandboxToolMissing,
    /// No firewall rule of Fire's blocks this program (Windows).
    FirewallRuleAbsent,
    /// Whether a firewall rule blocks this program could not be read (Windows).
    FirewallUnknown,
    /// This system offers no confinement of this without an administrator.
    NetworkNotOnThisSystem,
    /// A low-integrity process may also write the low places the system gives every one: the
    /// low application-data and temporary folders, and the registry's low key (Windows).
    LowFolders,
    /// A container is started on the runtime's default network and is not kept off it (spec
    /// F10, D-F10-81).
    ContainerNetwork,
}

impl ConfineNote {
    /// The code as it is written.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotAsked => "NOT_ASKED",
            Self::NetworkNeeded => "NETWORK_NEEDED",
            Self::NetworkNotStated => "NETWORK_NOT_STATED",
            Self::LoopbackByPort => "LOOPBACK_BY_PORT",
            Self::LoopbackUnproven => "LOOPBACK_UNPROVEN",
            Self::LandlockUnavailable => "LANDLOCK_UNAVAILABLE",
            Self::LandlockNoNetwork => "LANDLOCK_NO_NETWORK",
            Self::TcpOnly => "TCP_ONLY",
            Self::SandboxToolMissing => "SANDBOX_TOOL_MISSING",
            Self::FirewallRuleAbsent => "FIREWALL_RULE_ABSENT",
            Self::FirewallUnknown => "FIREWALL_UNKNOWN",
            Self::NetworkNotOnThisSystem => "NETWORK_NOT_ON_THIS_SYSTEM",
            Self::LowFolders => "LOW_FOLDERS",
            Self::ContainerNetwork => "CONTAINER_NETWORK",
        }
    }

    /// The code's one sentence, for a person.
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::NotAsked => "Its writes are not confined: that is not asked of an engine.",
            Self::NetworkNeeded => {
                "It needs the network — its definition says so, or it fetches what it builds — so it is not kept off it."
            }
            Self::NetworkNotStated => "Its definition does not say what network it uses.",
            Self::LoopbackByPort => {
                "It talks to itself over the loopback address, which the kernel's rules cannot single out, so its network is not confined."
            }
            Self::LoopbackUnproven => {
                "It talks to itself over the loopback address, and no firewall rule is added until a machine shows that loopback is left alone."
            }
            Self::LandlockUnavailable => {
                "The kernel offers no Landlock rules (older than 5.13, or switched off), so nothing is confined."
            }
            Self::LandlockNoNetwork => {
                "The kernel's Landlock has no network rules (older than 6.7), so its network is not confined."
            }
            Self::TcpOnly => "Only TCP is confined: UDP and other protocols are not.",
            Self::SandboxToolMissing => {
                "The system's sandbox tool is not on this machine, so nothing is confined."
            }
            Self::FirewallRuleAbsent => {
                "No firewall rule of Fire's blocks this program, so its network is not confined."
            }
            Self::FirewallUnknown => {
                "Whether a firewall rule blocks this program could not be read, so it is not counted as confined."
            }
            Self::NetworkNotOnThisSystem => {
                "This system offers no way to confine it without an administrator."
            }
            Self::LowFolders => {
                "At low integrity it may still write the low folders the system gives every such program."
            }
            Self::ContainerNetwork => {
                "It runs in a container on the runtime's own network, which Fire does not confine."
            }
        }
    }
}

/// How one process is confined, as the launcher applied it (spec F10, D-F10-70).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Confinement {
    /// What keeps it off the network.
    pub network: Sandbox,
    /// What keeps its writes in place.
    pub writes: Sandbox,
    /// What is less than whole, each said. Empty: nothing is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<ConfineNote>,
    /// The Landlock version the kernel reported (Linux). Absent: not Linux, or not read.
    /// Nought: the kernel offers none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landlock_abi: Option<u32>,
}

impl Confinement {
    /// Nothing applied, for the reasons given.
    pub fn none(notes: Vec<ConfineNote>) -> Self {
        Self {
            network: Sandbox::None,
            writes: Sandbox::None,
            notes,
            landlock_abi: None,
        }
    }

    /// One line for a person: what keeps it off the network, what keeps its writes in place,
    /// and the codes of what is less than whole.
    pub fn line(&self) -> String {
        let line = format!(
            "network: {}, writes: {}",
            self.network.as_str(),
            self.writes.as_str()
        );
        if self.notes.is_empty() {
            return line;
        }
        let notes: Vec<&str> = self.notes.iter().map(|note| note.as_str()).collect();
        format!("{line} ({})", notes.join(", "))
    }
}

/// The name of the firewall rule that keeps the program at `program` — a path relative to the
/// state root, with forward slashes — off the network (spec F10, D-F10-68): `Ever-Fire-` and a
/// number of the path, so that one program has one rule however many instances run it, and the
/// name holds nothing a firewall's tool would have to quote. The rule's description names the
/// program.
pub fn firewall_rule_name(program: &str) -> String {
    // FNV-1a, 64 bits: a name, not a secret.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in program.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("Ever-Fire-{hash:016x}")
}

/// What a process is started as: the two things the launcher confines differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Launched {
    /// An engine's server: kept off the network as its definition says; its writes are not
    /// confined.
    Engine,
    /// A recipe's `run` step: no network, and writes inside its working folder only.
    Step,
    /// A tool that builds a Python environment (spec F04, D-F04-164): writes inside its working
    /// folder only, as a step's, and the network, which it fetches the lock's packages from.
    Build,
    /// An engine's server in a container (spec F10, D-F10-81): its containment is the
    /// runtime's, and Fire confines neither its network nor its writes. Linux only.
    Container,
}

/// What a start asks of the launcher for an engine's network, from its definition's statement
/// (spec F10, D-F10-65).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetworkAsk {
    /// Listen on its own port; open no connection. Asked for `none`, and where nothing is
    /// stated.
    ListenOnly,
    /// Listen on its own port; connect to the loopback address only.
    Loopback,
    /// Nothing: the definition says it needs the network.
    Open,
}

/// What a start asks for, from what the definition states. Not stated is asked as `none`: an
/// engine is kept off the network unless its definition says it needs it.
pub const fn network_ask(network: Option<NetworkUse>) -> NetworkAsk {
    match network {
        None | Some(NetworkUse::None) => NetworkAsk::ListenOnly,
        Some(NetworkUse::Loopback) => NetworkAsk::Loopback,
        Some(NetworkUse::Any) => NetworkAsk::Open,
    }
}

/// What the plan's system will apply to a process (spec F10, D-F10-71), before anything is
/// started. `rule_planned`: on Windows, whether the plan carries the firewall rule for this
/// engine (D-F10-69). On Linux the expectation holds where the kernel offers Landlock (6.7 or
/// later for the network); the real start says what it found.
pub fn expected(
    system: OsFamily,
    launched: Launched,
    network: Option<NetworkUse>,
    rule_planned: bool,
) -> Confinement {
    use ConfineNote as N;

    // Only an engine's definition states a network; a step asks for none whatever it says.
    let not_stated =
        (launched == Launched::Engine && network.is_none()).then_some(N::NetworkNotStated);
    let with = |network, writes, notes: Vec<ConfineNote>| Confinement {
        network,
        writes,
        notes: in_order(notes.into_iter().chain(not_stated).collect()),
        landlock_abi: None,
    };
    match (system, launched) {
        (OsFamily::Linux, Launched::Step) => {
            with(Sandbox::Landlock, Sandbox::Landlock, vec![N::TcpOnly])
        }
        (OsFamily::Macos, Launched::Step) => with(Sandbox::Profile, Sandbox::Profile, vec![]),
        (OsFamily::Windows, Launched::Step) => with(
            Sandbox::None,
            Sandbox::LowIntegrity,
            vec![N::NetworkNotOnThisSystem, N::LowFolders],
        ),
        // A tool that builds an environment fetches its packages: its writes are a step's, and
        // its network is not confined (spec F04, D-F04-164).
        (OsFamily::Linux, Launched::Build) => {
            with(Sandbox::None, Sandbox::Landlock, vec![N::NetworkNeeded])
        }
        (OsFamily::Macos, Launched::Build) => {
            with(Sandbox::None, Sandbox::Profile, vec![N::NetworkNeeded])
        }
        (OsFamily::Windows, Launched::Build) => with(
            Sandbox::None,
            Sandbox::LowIntegrity,
            vec![N::NetworkNeeded, N::LowFolders],
        ),
        (OsFamily::Linux, Launched::Engine) => match network_ask(network) {
            NetworkAsk::ListenOnly => with(
                Sandbox::Landlock,
                Sandbox::None,
                vec![N::NotAsked, N::TcpOnly],
            ),
            NetworkAsk::Loopback => with(
                Sandbox::None,
                Sandbox::None,
                vec![N::NotAsked, N::LoopbackByPort],
            ),
            NetworkAsk::Open => with(
                Sandbox::None,
                Sandbox::None,
                vec![N::NotAsked, N::NetworkNeeded],
            ),
        },
        (OsFamily::Macos, Launched::Engine) => match network_ask(network) {
            NetworkAsk::ListenOnly | NetworkAsk::Loopback => {
                with(Sandbox::Profile, Sandbox::None, vec![N::NotAsked])
            }
            NetworkAsk::Open => with(
                Sandbox::None,
                Sandbox::None,
                vec![N::NotAsked, N::NetworkNeeded],
            ),
        },
        (OsFamily::Windows, Launched::Engine) => match network {
            Some(NetworkUse::None) if rule_planned => {
                with(Sandbox::Firewall, Sandbox::None, vec![N::NotAsked])
            }
            Some(NetworkUse::None) => with(
                Sandbox::None,
                Sandbox::None,
                vec![N::NotAsked, N::FirewallRuleAbsent],
            ),
            None => with(Sandbox::None, Sandbox::None, vec![N::NotAsked]),
            Some(NetworkUse::Loopback) => with(
                Sandbox::None,
                Sandbox::None,
                vec![N::NotAsked, N::LoopbackUnproven],
            ),
            Some(NetworkUse::Any) => with(
                Sandbox::None,
                Sandbox::None,
                vec![N::NotAsked, N::NetworkNeeded],
            ),
        },
        // A container's processes are the runtime's: Fire applies nothing to them, and its
        // network is the runtime's default one. Elsewhere than Linux no container is started.
        (OsFamily::Linux, Launched::Container) => {
            Confinement::none(in_order(vec![N::NotAsked, N::ContainerNetwork]))
        }
        (OsFamily::Windows | OsFamily::Macos, Launched::Container) | (OsFamily::Other, _) => {
            Confinement::none(vec![N::NetworkNotOnThisSystem])
        }
    }
}

/// Notes in one order, each once, so that two equal sets of notes are equal lists.
pub fn in_order(mut notes: Vec<ConfineNote>) -> Vec<ConfineNote> {
    notes.sort_unstable();
    notes.dedup();
    notes
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ConfineNote as N;
    use serde_json::json;

    /// A-F10-26: the row of D-F10-65 … D-F10-68 for every system, kind and statement.
    #[test]
    fn the_expected_confinement_is_the_table_of_the_spec() {
        let all = [
            None,
            Some(NetworkUse::None),
            Some(NetworkUse::Loopback),
            Some(NetworkUse::Any),
        ];
        for network in all {
            // A step asks for the same on every statement: the definition is an engine's.
            let step = expected(OsFamily::Linux, Launched::Step, network, false);
            assert_eq!(
                (step.network, step.writes),
                (Sandbox::Landlock, Sandbox::Landlock)
            );
            let step = expected(OsFamily::Macos, Launched::Step, network, false);
            assert_eq!(
                (step.network, step.writes),
                (Sandbox::Profile, Sandbox::Profile)
            );
            let step = expected(OsFamily::Windows, Launched::Step, network, false);
            assert_eq!(
                (step.network, step.writes),
                (Sandbox::None, Sandbox::LowIntegrity)
            );
            assert!(step.notes.contains(&N::NetworkNotOnThisSystem));
            assert!(step.notes.contains(&N::LowFolders));
            let other = expected(OsFamily::Other, Launched::Engine, network, true);
            assert_eq!(
                (other.network, other.writes),
                (Sandbox::None, Sandbox::None)
            );
        }

        let engine = |system, network, planned| {
            let found = expected(system, Launched::Engine, network, planned);
            assert_eq!(
                found.writes,
                Sandbox::None,
                "an engine's writes are not asked"
            );
            assert!(found.notes.contains(&N::NotAsked));
            (found.network, found.notes)
        };
        // Linux: not stated is asked as `none`; `loopback` cannot be said by port.
        assert_eq!(engine(OsFamily::Linux, None, false).0, Sandbox::Landlock);
        assert!(
            engine(OsFamily::Linux, None, false)
                .1
                .contains(&N::NetworkNotStated)
        );
        assert!(
            engine(OsFamily::Linux, Some(NetworkUse::None), false)
                .1
                .contains(&N::TcpOnly)
        );
        assert_eq!(
            engine(OsFamily::Linux, Some(NetworkUse::Loopback), false),
            (Sandbox::None, vec![N::NotAsked, N::LoopbackByPort])
        );
        assert_eq!(
            engine(OsFamily::Linux, Some(NetworkUse::Any), false),
            (Sandbox::None, vec![N::NotAsked, N::NetworkNeeded])
        );
        // macOS: a profile for `none`, `loopback` and not stated.
        for network in [None, Some(NetworkUse::None), Some(NetworkUse::Loopback)] {
            assert_eq!(engine(OsFamily::Macos, network, false).0, Sandbox::Profile);
        }
        assert_eq!(
            engine(OsFamily::Macos, Some(NetworkUse::Any), false).0,
            Sandbox::None
        );
        // Windows: the rule only for `none`, and only when the plan carries it.
        assert_eq!(
            engine(OsFamily::Windows, Some(NetworkUse::None), true).0,
            Sandbox::Firewall
        );
        assert_eq!(
            engine(OsFamily::Windows, Some(NetworkUse::None), false),
            (Sandbox::None, vec![N::NotAsked, N::FirewallRuleAbsent])
        );
        assert_eq!(
            engine(OsFamily::Windows, None, true),
            (Sandbox::None, vec![N::NotAsked, N::NetworkNotStated])
        );
        assert_eq!(
            engine(OsFamily::Windows, Some(NetworkUse::Loopback), true),
            (Sandbox::None, vec![N::NotAsked, N::LoopbackUnproven])
        );
        assert_eq!(
            engine(OsFamily::Windows, Some(NetworkUse::Any), true).0,
            Sandbox::None
        );
    }

    #[test]
    fn a_confinement_is_written_with_its_words_and_codes() {
        let confinement = Confinement {
            network: Sandbox::Landlock,
            writes: Sandbox::None,
            notes: vec![N::NotAsked, N::TcpOnly],
            landlock_abi: Some(4),
        };
        assert_eq!(
            serde_json::to_value(&confinement).unwrap(),
            json!({ "network": "landlock", "writes": "none", "notes": ["NOT_ASKED", "TCP_ONLY"], "landlock_abi": 4 })
        );
        assert_eq!(
            confinement.line(),
            "network: landlock, writes: none (NOT_ASKED, TCP_ONLY)"
        );
        for note in [
            N::NotAsked,
            N::NetworkNeeded,
            N::NetworkNotStated,
            N::LoopbackByPort,
            N::LoopbackUnproven,
            N::LandlockUnavailable,
            N::LandlockNoNetwork,
            N::TcpOnly,
            N::SandboxToolMissing,
            N::FirewallRuleAbsent,
            N::FirewallUnknown,
            N::NetworkNotOnThisSystem,
            N::LowFolders,
        ] {
            assert_eq!(serde_json::to_value(note).unwrap(), json!(note.as_str()));
            assert!(note.sentence().ends_with('.'));
        }
        for sandbox in [
            Sandbox::Landlock,
            Sandbox::Profile,
            Sandbox::Firewall,
            Sandbox::LowIntegrity,
            Sandbox::None,
        ] {
            assert_eq!(
                serde_json::to_value(sandbox).unwrap(),
                json!(sandbox.as_str())
            );
        }
    }

    #[test]
    fn not_stated_is_asked_as_none() {
        assert_eq!(network_ask(None), NetworkAsk::ListenOnly);
        assert_eq!(network_ask(Some(NetworkUse::None)), NetworkAsk::ListenOnly);
        assert_eq!(
            network_ask(Some(NetworkUse::Loopback)),
            NetworkAsk::Loopback
        );
        assert_eq!(network_ask(Some(NetworkUse::Any)), NetworkAsk::Open);
    }

    #[test]
    fn a_container_says_its_network_is_not_confined_on_linux_and_is_nothing_elsewhere() {
        assert_eq!(N::ContainerNetwork.as_str(), "CONTAINER_NETWORK");
        assert_eq!(
            serde_json::to_value(N::ContainerNetwork).unwrap(),
            json!("CONTAINER_NETWORK")
        );
        assert!(N::ContainerNetwork.sentence().ends_with('.'));
        let linux = expected(OsFamily::Linux, Launched::Container, None, false);
        assert_eq!(linux.network, Sandbox::None);
        assert_eq!(linux.writes, Sandbox::None);
        assert_eq!(linux.notes, vec![N::NotAsked, N::ContainerNetwork]);
        // What its definition says of the network does not change what the runtime does.
        for network in [Some(NetworkUse::None), Some(NetworkUse::Any)] {
            assert_eq!(
                expected(OsFamily::Linux, Launched::Container, network, false),
                linux
            );
        }
        for system in [OsFamily::Windows, OsFamily::Macos] {
            assert_eq!(
                expected(system, Launched::Container, None, false),
                Confinement::none(vec![N::NetworkNotOnThisSystem])
            );
        }
    }

    /// Spec F04, D-F04-164 (A-F04-76): a tool that builds an environment has a step's writes
    /// and the network, on every system, and says why its network is not confined.
    #[test]
    fn a_build_confines_writes_as_a_step_and_says_it_needs_the_network() {
        for (system, writes) in [
            (OsFamily::Linux, Sandbox::Landlock),
            (OsFamily::Macos, Sandbox::Profile),
            (OsFamily::Windows, Sandbox::LowIntegrity),
        ] {
            let build = expected(system, Launched::Build, None, false);
            let step = expected(system, Launched::Step, None, false);
            assert_eq!(build.writes, writes);
            assert_eq!(build.writes, step.writes);
            assert_eq!(build.network, Sandbox::None);
            assert!(build.notes.contains(&N::NetworkNeeded), "{build:?}");
            // What a definition states of the network is an engine's, never a tool's.
            assert!(!build.notes.contains(&N::NetworkNotStated));
        }
    }
}
