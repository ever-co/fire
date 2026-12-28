// SPDX-License-Identifier: Apache-2.0
//! Who listens on a loopback port (spec F10, D-F10-130).
//!
//! Any account of the machine may bind a free loopback port. An instance of an install Fire
//! did not make is reached on the port the scan found it answering on; while its server is not
//! running, another account's program can take that port, answer its probes, and be handed every
//! request Fire routes there. So before each start of such an instance, and before each request
//! is routed to it, the owner of every socket listening on its port is read from the system, and
//! only the accounts the instance records are let through. An owner that cannot be read is no
//! owner: the reading fails closed.
//!
//! - Linux: the `uid` of each listening socket in `/proc/net/tcp` and `/proc/net/tcp6`, written
//!   `uid:<n>`.
//! - Windows: the process that owns each listener in the system's TCP table, and the user of
//!   that process's token, written as the system writes an account's identifier.
//! - Elsewhere: not built; every reading fails, and no such instance is reached.

use std::net::{Ipv4Addr, Ipv6Addr};

/// Reads who owns the sockets listening on a port.
pub trait SocketOwners {
    /// The accounts that own a socket listening on `port` on the loopback address or on every
    /// address, sorted, each once. Empty: nothing listens there. `Err`: who listens could not
    /// be read, which a caller takes as a refusal.
    fn listening(&self, port: u16) -> Result<Vec<String>, String>;
}

/// The system's own reading.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemSockets;

impl SocketOwners for SystemSockets {
    fn listening(&self, port: u16) -> Result<Vec<String>, String> {
        let mut owners = listening_here(port)?;
        owners.sort();
        owners.dedup();
        Ok(owners)
    }
}

/// The account this process runs as, written as [`SocketOwners`] writes an owner. `Err`: the
/// system did not say.
pub fn own_account() -> std::io::Result<String> {
    #[cfg(unix)]
    {
        Ok(format!("uid:{}", crate::os::host::effective_uid()))
    }
    #[cfg(windows)]
    {
        crate::os::host::own_identifier()
    }
}

#[cfg(target_os = "linux")]
fn listening_here(port: u16) -> Result<Vec<String>, String> {
    let mut owners = Vec::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        match std::fs::read_to_string(table) {
            Ok(text) => owners.extend(listeners_in(&text, port)),
            // A kernel without IPv6 has no second table, and no listener in it.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && table.ends_with('6') => {}
            Err(error) => return Err(format!("{table} could not be read: {}", error.kind())),
        }
    }
    Ok(owners)
}

#[cfg(windows)]
fn listening_here(port: u16) -> Result<Vec<String>, String> {
    crate::os::host::listener_owners(port).map_err(|error| error.to_string())
}

#[cfg(not(any(target_os = "linux", windows)))]
fn listening_here(_port: u16) -> Result<Vec<String>, String> {
    Err("who listens on a port is not read on this system".to_owned())
}

/// Whether a listener's local address reaches the loopback address: the loopback address
/// itself, or every address.
fn reaches_loopback(v4: Option<Ipv4Addr>, v6: Option<Ipv6Addr>) -> bool {
    v4.is_some_and(|address| address.is_loopback() || address.is_unspecified())
        || v6.is_some_and(|address| {
            address.is_loopback()
                || address.is_unspecified()
                || address
                    .to_ipv4_mapped()
                    .is_some_and(|mapped| mapped.is_loopback() || mapped.is_unspecified())
        })
}

/// An address as `/proc/net/tcp` writes it: each 32-bit word in hexadecimal, in the order of the
/// machine's own memory.
fn address_of(hex: &str) -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
    let words: Option<Vec<[u8; 4]>> = hex
        .as_bytes()
        .chunks(8)
        .map(|word| {
            std::str::from_utf8(word)
                .ok()
                .and_then(|word| u32::from_str_radix(word, 16).ok())
                .map(u32::to_ne_bytes)
        })
        .collect();
    match words.as_deref() {
        Some([one]) => (Some(Ipv4Addr::from(*one)), None),
        Some(four) if four.len() == 4 => {
            let mut octets = [0_u8; 16];
            for (at, word) in four.iter().enumerate() {
                octets[at * 4..at * 4 + 4].copy_from_slice(word);
            }
            (None, Some(Ipv6Addr::from(octets)))
        }
        _ => (None, None),
    }
}

/// The owners of the sockets listening on `port` in a table of `/proc/net/tcp`'s form, whose
/// local address reaches the loopback address, each written `uid:<n>`. A line that does not
/// read is passed over.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn listeners_in(table: &str, port: u16) -> Vec<String> {
    /// `TCP_LISTEN`, as the kernel writes a socket's state.
    const LISTEN: &str = "0A";
    /// The base the kernel writes addresses and their numbers in.
    const HEX: u32 = 16;
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let columns: Vec<&str> = line.split_whitespace().collect();
            let (local, state, uid) = (columns.get(1)?, columns.get(3)?, columns.get(7)?);
            let (address, at) = local.split_once(':')?;
            let listening_here =
                *state == LISTEN && u16::from_str_radix(at, HEX).ok() == Some(port);
            let (v4, v6) = address_of(address);
            (listening_here && reaches_loopback(v4, v6))
                .then(|| uid.parse::<u32>().ok().map(|uid| format!("uid:{uid}")))
                .flatten()
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Lines as a little-endian machine's kernel writes them: a listener of uid 1000 on
    /// 127.0.0.1:11434, one of uid 0 on every address at 8080, one on another address at
    /// 11434, and a connection — not a listener — of uid 1001 from 127.0.0.1:11434.
    const TCP: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:2CAA 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 41001 1 0000000000000000 100 0 0 10 0
   1: 00000000:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 41002 1 0000000000000000 100 0 0 10 0
   2: 0A01A8C0:2CAA 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1002        0 41003 1 0000000000000000 100 0 0 10 0
   3: 0100007F:2CAA 0100007F:D431 01 00000000:00000000 00:00000000 00000000  1001        0 41004 1 0000000000000000 100 0 0 10 0
";

    /// `::1` at 11434 of uid 1003; `::` at 8080 of uid 0; `::ffff:127.0.0.1` at 9000 of uid 1004.
    const TCP6: &str = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000001000000:2CAA 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1003        0 51001 1 0000000000000000 100 0 0 10 0
   1: 00000000000000000000000000000000:1F90 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 51002 1 0000000000000000 100 0 0 10 0
   2: 0000000000000000FFFF00000100007F:2328 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1004        0 51003 1 0000000000000000 100 0 0 10 0
";

    #[cfg(target_endian = "little")]
    #[test]
    fn a_listener_on_the_loopback_address_or_every_address_is_found_with_its_owner() {
        assert_eq!(listeners_in(TCP, 11434), vec!["uid:1000"]);
        assert_eq!(listeners_in(TCP, 8080), vec!["uid:0"]);
        assert_eq!(listeners_in(TCP6, 11434), vec!["uid:1003"]);
        assert_eq!(listeners_in(TCP6, 8080), vec!["uid:0"]);
        assert_eq!(listeners_in(TCP6, 9000), vec!["uid:1004"]);
        assert_eq!(listeners_in(TCP, 9999), Vec::<String>::new());
    }

    #[test]
    fn a_line_that_does_not_read_is_passed_over() {
        assert_eq!(
            listeners_in("header\nnot a line\n 0: zz:yy 0 0A\n", 1),
            Vec::<String>::new()
        );
    }

    /// The system's own reading of the test's own listener names the test's own account, on the
    /// systems where it is built; elsewhere it fails, and nothing is reached.
    #[test]
    fn the_systems_reading_names_the_owner_of_a_listener_of_this_process() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let read = SystemSockets.listening(port);
        if cfg!(any(target_os = "linux", windows)) {
            assert_eq!(read.unwrap(), vec![own_account().unwrap()]);
        } else {
            assert!(read.is_err());
        }
        drop(listener);
    }
}
