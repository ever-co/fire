// SPDX-License-Identifier: Apache-2.0
//! Ports of the loopback address (spec F10, D-F10-12, D-F10-16, D-F10-28).
//!
//! Fire chooses the port an engine listens on, tells a taken port from a crash, checks that
//! an engine listens on the loopback address and nowhere else, and offers the listener that
//! no second program can bind beside — which is also what F12's own listener is bound with.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::time::Duration;

/// Binds `127.0.0.1` at `port` so that no second program can bind the same port beside it.
/// `0` asks the system for a free port.
///
/// Windows documents cases in which a second socket that asks to reuse an address is bound
/// beside the first and takes its connections: there the listener is made with the system's
/// exclusive option, set before the bind, which rules out every one of them. On Linux and macOS the system refuses a second bind of one
/// address and port as it is, the reuse option included, so the standard library's listener
/// is already exclusive.
pub fn loopback_listener(port: u16) -> io::Result<TcpListener> {
    #[cfg(windows)]
    {
        crate::os::windows::exclusive_listener(port)
    }
    #[cfg(not(windows))]
    {
        TcpListener::bind((Ipv4Addr::LOCALHOST, port))
    }
}

/// A port of the loopback address that is free at this moment. The socket that found it is
/// closed again, so another program can take the port before the engine binds it: a start
/// that loses that race is made again on another port (D-F10-12).
pub fn free_port() -> io::Result<u16> {
    Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port())
}

/// Whether somebody holds `port` on the loopback address now: it cannot be bound. Asked
/// after an engine has ended, "somebody" is somebody else.
pub fn is_held(port: u16) -> bool {
    match loopback_listener(port) {
        Ok(_) => false,
        // "In use", or "not allowed" where the holder bound it exclusively.
        Err(error) => matches!(
            error.kind(),
            io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
        ),
    }
}

/// One address of this machine that is not the loopback address. `None`: the machine has
/// none, or does not know itself by a name that leads to one.
///
/// The address is found through the machine's own name, which the system answers without
/// sending anything and without opening a socket that could be asked to receive.
pub fn own_address() -> Option<Ipv4Addr> {
    let name = gethostname::gethostname();
    let name = name.to_str()?;
    (name, 0)
        .to_socket_addrs()
        .ok()?
        .find_map(|address| match address.ip() {
            IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
            _ => None,
        })
}

/// What the check of D-F10-16 found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Beyond {
    /// The machine has no address but the loopback one, so nothing could be tried.
    NoOtherAddress,
    /// The machine's other address does not answer on the engine's number: as it should be.
    Closed,
    /// A connection opened on the machine's other address: the engine listens on more than
    /// the loopback address.
    Open(Ipv4Addr),
}

/// Tries to reach the engine's number on the machine's own address that is not the loopback
/// one. The check sees one address and not every interface: it catches the common mistake, a
/// server bound to every address.
#[cfg(test)]
pub(crate) fn beyond_loopback(port: u16, wait: Duration) -> Beyond {
    beyond_loopback_at(own_address(), port, wait)
}

/// The same, on `address`: the machine's other address as it was found (D-F10-50), or `None`.
pub(crate) fn beyond_loopback_at(address: Option<Ipv4Addr>, port: u16, wait: Duration) -> Beyond {
    let Some(address) = address else {
        return Beyond::NoOtherAddress;
    };
    match TcpStream::connect_timeout(&SocketAddr::from((address, port)), wait) {
        Ok(_) => Beyond::Open(address),
        Err(_) => Beyond::Closed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_bind_is_refused() {
        let first = loopback_listener(0).unwrap();
        let port = first.local_addr().unwrap().port();
        assert!(first.local_addr().unwrap().ip().is_loopback());
        assert!(loopback_listener(port).is_err());
        // The standard library's listener asks to reuse the address on Linux and macOS.
        assert!(TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_err());
    }

    #[test]
    fn a_port_held_by_someone_else_is_seen_as_held() {
        let port = free_port().unwrap();
        assert!(!is_held(port), "a port nobody holds");
        let holder = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
        assert!(is_held(port), "a port held the plain way");
        drop(holder);
        let holder = loopback_listener(port).unwrap();
        assert!(is_held(port), "a port held exclusively");
        drop(holder);
        assert!(!is_held(port), "a port that was let go");
    }

    #[test]
    fn a_loopback_listener_is_not_reached_on_the_machines_other_address() {
        let listener = loopback_listener(0).unwrap();
        let port = listener.local_addr().unwrap().port();
        let found = beyond_loopback(port, Duration::from_millis(300));
        assert!(
            matches!(found, Beyond::Closed | Beyond::NoOtherAddress),
            "{found:?}"
        );
    }
}
