// SPDX-License-Identifier: Apache-2.0
//! AMD: what the kernel's compute driver says about each card, and what ROCm's management library
//! and `rocminfo` add (spec F02, D-F02-40).
//!
//! The parsers here take text and return facts, so they are tested on every platform. The `gfx`
//! target is read from the kernel's own topology files — the same numbers the ROCm runtime names
//! a target from — so it is known on a machine with no ROCm installed at all. Turning a packed
//! version into a target name is the runtime's naming rule, not a table of devices: a table of
//! devices belongs to the knowledge base.

#![allow(
    clippy::doc_markdown,
    reason = "ROCm is the vendor's name for its stack, not code"
)]

use fire_types::facts::{Confidence, Source, UnknownReason};
use fire_types::{DeviceId, GpuLink, GpuLinkKind, GpuVendor};

use crate::gpu::{Adapter, Backend, normalise_pci_address};

/// Where the compute driver keeps one folder per node (each processor and each card).
pub const TOPOLOGY: &str = "/sys/class/kfd/kfd/topology/nodes";

/// The link type the compute driver gives AMD's direct card-to-card link.
const LINK_TYPE_XGMI: u64 = 11;

/// One node of the compute driver's topology, as its `properties` file states it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Node {
    /// The node's number, which is the name of its folder.
    pub index: u32,
    /// The target's three numbers packed into one; nought for a processor node.
    pub gfx_target_version: Option<u64>,
    /// The vector units.
    pub simd_count: Option<u64>,
    /// The vector units per compute unit.
    pub simd_per_cu: Option<u64>,
    /// The PCI domain.
    pub domain: Option<u64>,
    /// The bus, device and function, packed.
    pub location_id: Option<u64>,
}

impl Node {
    /// The card's bus address, `0000:03:00.0`, from the domain and the packed location.
    pub fn address(&self) -> Option<String> {
        let location = self.location_id?;
        Some(format!(
            "{:04x}:{:02x}:{:02x}.{:x}",
            self.domain.unwrap_or(0),
            (location >> 8) & 0xff,
            (location >> 3) & 0x1f,
            location & 0x7
        ))
    }

    /// The target's name, where the node is a card.
    pub fn gfx(&self) -> Option<String> {
        gfx_name(self.gfx_target_version?)
    }

    /// The compute units: the vector units divided by the vector units each unit holds.
    pub fn compute_units(&self) -> Option<u32> {
        let simd = self.simd_count.filter(|count| *count > 0)?;
        let per = self.simd_per_cu.filter(|count| *count > 0)?;
        u32::try_from(simd / per).ok()
    }
}

/// Reads one node's `properties` file: one `name value` pair per line.
pub fn node(index: u32, text: &str) -> Node {
    let value = |name: &str| {
        text.lines().find_map(|line| {
            let mut parts = line.split_whitespace();
            (parts.next() == Some(name))
                .then(|| parts.next())
                .flatten()
                .and_then(|value| value.parse::<u64>().ok())
        })
    };
    Node {
        index,
        gfx_target_version: value("gfx_target_version"),
        simd_count: value("simd_count"),
        simd_per_cu: value("simd_per_cu"),
        domain: value("domain"),
        location_id: value("location_id"),
    }
}

/// The target name of a packed version: `major·10000 + minor·100 + stepping` becomes `gfx`, the
/// major, the minor, and the stepping as one hexadecimal digit — `90010` is `gfx90a`.
pub fn gfx_name(version: u64) -> Option<String> {
    if version == 0 {
        return None;
    }
    let major = version / 10_000;
    let minor = (version / 100) % 100;
    let stepping = version % 100;
    (major > 0 && minor < 16 && stepping < 16).then(|| format!("gfx{major}{minor:x}{stepping:x}"))
}

/// One link between two nodes, from an `io_links/*/properties` file: its type, and the nodes at
/// either end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    /// The link type.
    pub kind: u64,
    /// The node it starts at.
    pub from: u32,
    /// The node it ends at.
    pub to: u32,
}

/// Reads one link's `properties` file.
pub fn link(text: &str) -> Option<Link> {
    let value = |name: &str| {
        text.lines().find_map(|line| {
            let mut parts = line.split_whitespace();
            (parts.next() == Some(name))
                .then(|| parts.next())
                .flatten()
                .and_then(|value| value.parse::<u64>().ok())
        })
    };
    Some(Link {
        kind: value("type")?,
        from: u32::try_from(value("node_from")?).ok()?,
        to: u32::try_from(value("node_to")?).ok()?,
    })
}

/// Puts what the topology says on the AMD adapters it describes, matched by bus address. `nodes`
/// and `links` are what was read; `None` when the topology could not be read at all.
pub fn apply_topology(adapters: &mut [Adapter], topology: Option<(&[Node], &[Link])>) {
    for adapter in adapters
        .iter_mut()
        .filter(|adapter| adapter.vendor == GpuVendor::Amd)
    {
        let Some((nodes, links)) = topology else {
            adapter.miss(
                "compute.amd_gfx",
                UnknownReason::FileAbsent,
                "the compute driver's topology is not there",
            );
            adapter.miss(
                "compute.core_count",
                UnknownReason::FileAbsent,
                "the compute driver's topology is not there",
            );
            continue;
        };
        let Some(address) = adapter.pci_address.as_deref().map(normalise_pci_address) else {
            continue;
        };
        let Some(node) = nodes
            .iter()
            .find(|node| node.address().is_some_and(|known| known == address))
        else {
            adapter.miss(
                "compute.amd_gfx",
                UnknownReason::ParseFailed,
                "the compute driver's topology lists no node for this card",
            );
            continue;
        };
        if let Some(gfx) = node.gfx() {
            adapter.amd_gfx = Some(gfx);
            adapter.vouch("compute.amd_gfx", Source::Sysfs, Confidence::High);
        }
        if let Some(units) = node.compute_units() {
            adapter.core_count = Some(units);
            adapter.vouch("compute.core_count", Source::Sysfs, Confidence::High);
        }
        let mut peers: Vec<GpuLink> = Vec::new();
        for link in links
            .iter()
            .filter(|link| link.kind == LINK_TYPE_XGMI && link.from == node.index)
        {
            let Some(peer) = nodes
                .iter()
                .find(|other| other.index == link.to)
                .and_then(Node::address)
            else {
                continue;
            };
            let peer = DeviceId::gpu_pci(&peer);
            match peers.iter_mut().find(|known| known.peer == peer) {
                Some(known) => known.count += 1,
                None => peers.push(GpuLink {
                    peer,
                    kind: GpuLinkKind::Xgmi,
                    count: 1,
                }),
            }
        }
        adapter.links = Some(peers);
    }
}

/// One agent `rocminfo` describes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Agent {
    /// The target name, `gfx1100`.
    pub name: Option<String>,
    /// Whether the agent is a graphics processor.
    pub gpu: bool,
    /// The bus, device and function, packed as the compute driver packs them.
    pub bdfid: Option<u64>,
    /// The compute units.
    pub compute_units: Option<u32>,
}

/// Reads `rocminfo`'s text: one block per agent, each a list of `Key: value` lines.
pub fn rocminfo(text: &str) -> Vec<Agent> {
    let mut agents = Vec::new();
    let mut current: Option<Agent> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Agent ") && !trimmed.contains(':') {
            if let Some(agent) = current.take() {
                agents.push(agent);
            }
            current = Some(Agent::default());
            continue;
        }
        let Some(agent) = current.as_mut() else {
            continue;
        };
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            // The first `Name:` of a block is the agent's; a later one names an instruction set.
            "Name" if agent.name.is_none() => agent.name = crate::text::non_empty(value),
            "Device Type" => agent.gpu = value == "GPU",
            "BDFID" => agent.bdfid = value.parse().ok(),
            "Compute Unit" => agent.compute_units = value.parse().ok(),
            _ => {}
        }
    }
    if let Some(agent) = current {
        agents.push(agent);
    }
    agents.retain(|agent| agent.gpu);
    agents
}

/// Puts what `rocminfo` says on the AMD adapters whose target is still missing, matched by bus,
/// device and function.
pub fn apply_rocminfo(adapters: &mut [Adapter], agents: &[Agent]) {
    for adapter in adapters
        .iter_mut()
        .filter(|adapter| adapter.vendor == GpuVendor::Amd && adapter.amd_gfx.is_none())
    {
        let Some(address) = adapter.pci_address.as_deref().map(normalise_pci_address) else {
            continue;
        };
        let found = agents.iter().find(|agent| {
            agent.bdfid.is_some_and(|bdfid| {
                Node {
                    location_id: Some(bdfid),
                    ..Node::default()
                }
                .address()
                .is_some_and(|known| known[4..] == address[4..])
            })
        });
        let Some(agent) = found else { continue };
        if let Some(name) = agent.name.clone().filter(|name| name.starts_with("gfx")) {
            adapter.amd_gfx = Some(name);
            adapter.vouch("compute.amd_gfx", Source::Cli, Confidence::Medium);
            adapter.missing.remove("compute.amd_gfx");
        }
        if adapter.core_count.is_none()
            && let Some(units) = agent.compute_units
        {
            adapter.core_count = Some(units);
            adapter.vouch("compute.core_count", Source::Cli, Confidence::Medium);
            adapter.missing.remove("compute.core_count");
        }
    }
}

/// What ROCm's management library said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SmiReading {
    /// The library is not installed.
    Absent,
    /// It is installed and could not be used; the text says which step failed.
    Failed(String),
    /// The bus addresses of the cards it lists.
    Listed(Vec<String>),
}

impl SmiReading {
    /// Why a card this reading did not list is not known to the backend.
    pub fn unlisted(&self) -> (UnknownReason, &'static str) {
        match self {
            Self::Absent => (
                UnknownReason::LibraryAbsent,
                "ROCm's management library is not installed",
            ),
            Self::Failed(_) => (
                UnknownReason::ApiFailed,
                "ROCm's management library is installed and could not be used",
            ),
            Self::Listed(_) => (
                UnknownReason::ApiFailed,
                "ROCm's management library lists no device for this card",
            ),
        }
    }
}

/// The bus address of a packed id as ROCm's management library writes it: the domain in the
/// upper half, then the bus, device and function as the compute driver packs them.
pub fn smi_address(bdfid: u64) -> String {
    let domain = bdfid >> 32;
    Node {
        domain: Some(domain),
        location_id: Some(bdfid & 0xffff),
        ..Node::default()
    }
    .address()
    .unwrap_or_default()
}

/// Marks the cards ROCm's management library lists.
pub fn apply_smi(adapters: &mut [Adapter], reading: &SmiReading) {
    let SmiReading::Listed(addresses) = reading else {
        return;
    };
    for adapter in adapters.iter_mut() {
        let Some(address) = adapter.pci_address.as_deref().map(normalise_pci_address) else {
            continue;
        };
        if addresses
            .iter()
            .any(|listed| normalise_pci_address(listed) == address)
        {
            adapter.listed_by.insert(Backend::Rocm);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card node's `properties`, written from the format the compute driver documents (one
    /// `name value` pair per line); the figures are written for the test, not captured.
    const CARD: &str = "cpu_cores_count 0\nsimd_count 192\nmem_banks_count 1\n\
        gfx_target_version 110000\nsimd_per_cu 2\nvendor_id 4098\ndevice_id 29772\n\
        location_id 768\ndomain 0\ndrm_render_minor 128\n";
    const PROCESSOR: &str = "cpu_cores_count 16\nsimd_count 0\ngfx_target_version 0\n";

    #[test]
    fn a_packed_version_becomes_the_target_name() {
        for (packed, name) in [
            (90_000, "gfx900"),
            (90_010, "gfx90a"),
            (90_402, "gfx942"),
            (100_300, "gfx1030"),
            (110_000, "gfx1100"),
            (110_501, "gfx1151"),
            (120_001, "gfx1201"),
        ] {
            assert_eq!(gfx_name(packed).as_deref(), Some(name), "{packed}");
        }
        assert_eq!(gfx_name(0), None);
        assert_eq!(gfx_name(110_099), None);
    }

    #[test]
    fn a_card_node_gives_its_address_target_and_compute_units() {
        let card = node(1, CARD);
        assert_eq!(card.address().as_deref(), Some("0000:03:00.0"));
        assert_eq!(card.gfx().as_deref(), Some("gfx1100"));
        assert_eq!(card.compute_units(), Some(96));
        let processor = node(0, PROCESSOR);
        assert_eq!(processor.gfx(), None);
        assert_eq!(processor.compute_units(), None);
        assert_eq!(
            node(2, "not a properties file"),
            Node {
                index: 2,
                ..Node::default()
            }
        );
    }

    fn amd(address: &str) -> Adapter {
        Adapter {
            vendor: GpuVendor::Amd,
            pci_vendor_id: Some(0x1002),
            pci_address: Some(address.to_owned()),
            source: Source::Sysfs,
            ..Adapter::default()
        }
    }

    #[test]
    fn the_topology_lands_on_the_card_at_its_address_with_its_links() {
        let mut first = node(1, CARD);
        first.index = 1;
        let mut second = node(2, &CARD.replace("location_id 768", "location_id 1024"));
        second.index = 2;
        let nodes = vec![node(0, PROCESSOR), first, second];
        let links = vec![
            link("type 11\nnode_from 1\nnode_to 2\nweight 15\n").unwrap(),
            link("type 2\nnode_from 1\nnode_to 0\n").unwrap(),
        ];
        let mut adapters = vec![amd("0000:03:00.0"), amd("0000:04:00.0")];
        apply_topology(&mut adapters, Some((&nodes, &links)));
        assert_eq!(adapters[0].amd_gfx.as_deref(), Some("gfx1100"));
        assert_eq!(adapters[0].core_count, Some(96));
        let peers = adapters[0].links.as_ref().unwrap();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].peer.as_str(), "gpu:pci:0000:04:00.0");
        assert_eq!(peers[0].kind, GpuLinkKind::Xgmi);
        // The second card has no link from it in this set: a fact, not a gap.
        assert_eq!(adapters[1].links.as_deref(), Some(&[][..]));
    }

    #[test]
    fn no_topology_is_said_and_never_a_panic() {
        let mut adapters = vec![amd("0000:03:00.0")];
        apply_topology(&mut adapters, None);
        assert_eq!(adapters[0].amd_gfx, None);
        assert_eq!(
            adapters[0].missing["compute.amd_gfx"].0,
            UnknownReason::FileAbsent
        );
        assert_eq!(link("type eleven"), None);
    }

    /// `rocminfo`'s text, written from its documented layout: a header, then one block per agent
    /// with `Key: value` lines. The figures are written for the test, not captured.
    const ROCMINFO: &str = "ROCk module is loaded\n=====================\nHSA Agents\n\
        ==========\n*******\nAgent 1\n*******\n  Name:                    Example Processor\n\
        \x20 Device Type:             CPU\n  BDFID:                   0\n*******\nAgent 2\n\
        *******\n  Name:                    gfx1100\n  Marketing Name:          Example Card\n\
        \x20 Device Type:             GPU\n  BDFID:                   768\n\
        \x20 Compute Unit:            96\n  ISA Info:\n    ISA 1\n\
        \x20     Name:                    amdgcn-amd-amdhsa--gfx1100\n";

    #[test]
    fn rocminfo_names_each_card_and_its_compute_units() {
        let agents = rocminfo(ROCMINFO);
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].name.as_deref(), Some("gfx1100"));
        assert_eq!(agents[0].bdfid, Some(768));
        assert_eq!(agents[0].compute_units, Some(96));

        let mut adapters = vec![amd("0000:03:00.0")];
        apply_topology(&mut adapters, None);
        apply_rocminfo(&mut adapters, &agents);
        assert_eq!(adapters[0].amd_gfx.as_deref(), Some("gfx1100"));
        assert_eq!(
            adapters[0].vouched["compute.amd_gfx"],
            (Source::Cli, Confidence::Medium)
        );
        assert!(!adapters[0].missing.contains_key("compute.amd_gfx"));
    }

    #[test]
    fn the_management_library_marks_the_cards_it_lists() {
        assert_eq!(smi_address(768), "0000:03:00.0");
        assert_eq!(smi_address((1 << 32) | 0x300), "0001:03:00.0");
        let mut adapters = vec![amd("0000:03:00.0"), amd("0000:04:00.0")];
        apply_smi(
            &mut adapters,
            &SmiReading::Listed(vec!["0000:03:00.0".to_owned()]),
        );
        assert!(adapters[0].listed_by.contains(&Backend::Rocm));
        assert!(!adapters[1].listed_by.contains(&Backend::Rocm));
        assert_eq!(
            SmiReading::Absent.unlisted().0,
            UnknownReason::LibraryAbsent
        );
    }
}
