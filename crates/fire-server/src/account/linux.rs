// SPDX-License-Identifier: Apache-2.0
//! The account on the client end of the accepted TCP connection.

use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::net::{SocketAddr, SocketAddrV4};

use fire_state::{RelPath, StateDir, layout};
use fire_types::{InstallRecord, InstallScope};

use super::{Account, Path, TcpStream};

impl Account {
    pub(crate) fn server() -> Option<Self> {
        // Real, effective, saved and filesystem UIDs, in that order.
        let status = std::fs::read_to_string("/proc/thread-self/status").ok()?;
        let ids = status.lines().find_map(|line| line.strip_prefix("Uid:"))?;
        Some(Self {
            uid: ids.split_ascii_whitespace().nth(1)?.parse().ok()?,
        })
    }

    #[cfg(test)]
    pub(crate) fn other_for_test() -> Self {
        Self {
            uid: !Self::server().expect("server UID").uid,
        }
    }

    pub(crate) fn requester(stream: &TcpStream, root: &Path) -> Option<Self> {
        let client = Self::peer(stream)?;
        let install: InstallRecord = StateDir::new(root)
            .read_json(&RelPath::new(layout::files::INSTALL).ok()?)
            .ok()??;
        allowed(install.scope, Self::server()?, client)
    }

    pub(crate) fn peer(stream: &TcpStream) -> Option<Self> {
        let (SocketAddr::V4(client), SocketAddr::V4(server)) =
            (stream.peer_addr().ok()?, stream.local_addr().ok()?)
        else {
            return None;
        };
        // The listener is IPv4. A browser can connect to it with a
        // dual-stack socket, which Linux lists only in tcp6.
        [("/proc/net/tcp", false), ("/proc/net/tcp6", true)]
            .into_iter()
            .find_map(|(path, mapped)| {
                let table = File::open(path).ok()?.take(8 * 1024 * 1024);
                owner(
                    BufReader::new(table),
                    &endpoint(client, mapped),
                    &endpoint(server, mapped),
                )
            })
    }
}

fn allowed(scope: InstallScope, server: Account, client: Account) -> Option<Account> {
    (scope == InstallScope::System || server == client).then_some(client)
}

// The address is printed in native-endian 32-bit words. The port is in hex.
fn endpoint(addr: SocketAddrV4, mapped: bool) -> String {
    let ip = u32::from_ne_bytes(addr.ip().octets());
    let port = addr.port();
    if mapped {
        let marker = u32::from_ne_bytes([0, 0, 255, 255]);
        format!("0000000000000000{marker:08X}{ip:08X}:{port:04X}")
    } else {
        format!("{ip:08X}:{port:04X}")
    }
}

fn owner(table: impl BufRead, client: &str, server: &str) -> Option<Account> {
    for line in table.lines() {
        let line = line.ok()?;
        let mut fields = line.split_ascii_whitespace().skip(1);
        // Look up the connecting socket, never the accepted socket.
        if fields.next() != Some(client) || fields.next() != Some(server) {
            continue;
        }
        // Established or half-closed by the client. A TIME_WAIT row has
        // lost its owner and must never be treated as a root client.
        if !matches!(fields.next(), Some("01" | "04" | "05")) {
            continue;
        }
        let uid = fields.nth(3)?.parse().ok()?;
        if fields.nth(1)?.parse::<u64>().ok()? != 0 {
            return Some(Account { uid });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::net::{Ipv4Addr, TcpListener};

    #[test]
    fn the_connected_client_is_visible_in_the_kernel_table() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        for dest in [
            addr,
            SocketAddr::new(Ipv4Addr::LOCALHOST.to_ipv6_mapped().into(), addr.port()),
        ] {
            let client = match TcpStream::connect(dest) {
                Ok(stream) => stream,
                Err(error) if dest.is_ipv6() && error.raw_os_error() == Some(97) => continue,
                Err(error) => panic!("connect: {error}"),
            };
            let (accepted, _) = listener.accept().unwrap();
            assert_eq!(
                Account::peer(&accepted).unwrap(),
                Account::server().unwrap()
            );
            drop(client);
        }
    }

    #[test]
    fn a_service_launch_belongs_to_the_asking_account() {
        let server = Account { uid: 0 };
        let browser = Account { uid: 1001 };
        assert_eq!(allowed(InstallScope::User, server, browser), None);
        assert_eq!(allowed(InstallScope::User, browser, browser), Some(browser));
        assert_eq!(
            allowed(InstallScope::System, server, browser),
            Some(browser)
        );
    }

    #[test]
    fn only_the_connected_client_row_carries_its_owner() {
        let table = b"0: server client 01 0 0 0 0 0 45\n1: client other 01 0 0 0 2 0 20\n2: client server 01 0 0 0 1001 0 46\n";
        assert_eq!(
            owner(&table[..], "client", "server"),
            Some(Account { uid: 1001 })
        );
        for row in [
            "",
            "0: client server 06 0 0 0 0 0 0",
            "0: client server 01 0 0 0 0 0 0",
            "0: client server 01 0 0 0 xx 0 10",
        ] {
            assert_eq!(owner(row.as_bytes(), "client", "server"), None);
        }
    }
}
