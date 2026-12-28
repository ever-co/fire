// SPDX-License-Identifier: Apache-2.0
//! The extra listener (spec F19, D-F19-22, D-F19-23): one more address, named by the attachment
//! alone, on which the data plane — and nothing else — is served over TLS 1.3 with the machine
//! key's certificate.
//!
//! A watcher looks at `attachment.json` while the server runs. When the attachment names an
//! extra address it opens the listener, and when the attachment stops naming it, names another,
//! or is removed by a detach it closes it (D-F19-26, D-F19-41) — whoever wrote the file: this
//! server's `Host` or a one-shot command beside it. An address the machine does not hold, a port
//! something else holds or a key that cannot make a certificate leaves it `failed` with its
//! reason, and it is tried again at the next start of the server.
//!
//! On a connection, in order: the TLS handshake; the request read with this listener's own
//! connection cap; `Host` equal to the address and port, or to one of the attachment's host names
//! and the port; any `Origin` or `Sec-Fetch-Site` refused, `403 ORIGIN_NOT_ALLOWED`, since no
//! browser is a client here; no credential in the address; a data-plane key, always — the
//! keyless loopback option never applies; then the router, as on loopback.

use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fire_state::StateDir;
use fire_types::attachment::{ListenReason, ListenState, ListenerStatus, check_listen_extra};

use super::{NO_ROUTE, Shared, refuse_data, serve_data};
use crate::auth::present_key;
use crate::error::{ApiError, Reason};
use crate::guard;
use crate::http::Conn;
use crate::http::request::{Planes, Request, read_request};
use crate::http::response::{Response, drain};
use crate::tls::{self, MachineKeyPair};

/// How often the watcher looks at the attachment.
const LOOK: Duration = Duration::from_millis(200);
/// How often the accepting loop looks for a connection and for its end.
const POLL: Duration = Duration::from_millis(20);
/// The listener's own connection cap (D-F19-22): a flood of the controller's consumers cannot
/// take the slots the person and the controller need on loopback.
pub(crate) const MAX_CONNECTIONS: usize = 64;
/// How long a client has for the TLS handshake.
const HANDSHAKE: Duration = Duration::from_secs(10);

/// What the listener is open for. When any of it changes, it is opened again.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Wanted {
    address: IpAddr,
    port: u16,
    hostnames: Vec<String>,
}

/// The listener while it is open: its accepting thread, and the flag that ends it.
struct Open {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Open {
    fn close(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// What the attachment asks for now. `None`: no attachment, no extra address, no data plane to
/// serve on it, or an address the type's check refuses — which a file edited by hand could hold,
/// and which is never bound.
fn wanted_now(shared: &Shared) -> Option<Wanted> {
    shared.data.as_ref()?;
    let attachment = fire_state::attachment::read(&StateDir::new(shared.view.root())).ok()??;
    let extra = attachment.listen_extra?;
    // The whole check a request is held to (D-F19-22), again — the address, the port, the
    // number and the shape of the host names — because the file may have been edited by hand.
    if check_listen_extra(&extra).is_err() {
        return None;
    }
    Some(Wanted {
        address: extra.address,
        port: extra.port.unwrap_or(shared.port),
        hostnames: extra.hostnames,
    })
}

/// Starts the watcher, which ends with the server.
pub(super) fn watch(shared: &Arc<Shared>) {
    let watching = Arc::clone(shared);
    let _ = std::thread::Builder::new()
        .name("fire-server-extra".to_owned())
        .spawn(move || {
            let mut open: Option<Open> = None;
            // What was last acted on: a listener that failed is tried again when the attachment
            // asks for something else, or at the next start of the server (D-F19-22).
            let mut acted: Option<Wanted> = None;
            let mut said: Option<ListenerStatus> = None;
            while !watching.stopping.load(Ordering::SeqCst) {
                let wanted = wanted_now(&watching);
                if acted != wanted {
                    if let Some(closing) = open.take() {
                        closing.close();
                    }
                    acted.clone_from(&wanted);
                    let status = match wanted {
                        Some(wanted) => {
                            let (status, opened) = open_for(&watching, &wanted);
                            open = opened;
                            Some(status)
                        }
                        None => None,
                    };
                    if status != said {
                        watching.view.set_listen_extra(status.clone());
                        announce(&watching);
                        said = status;
                    }
                }
                std::thread::sleep(LOOK);
            }
            if let Some(closing) = open.take() {
                closing.close();
            }
        });
}

/// The `attachment` event with the view as it stands now (D-F19-8): the listener opened,
/// failed or closed.
fn announce(shared: &Shared) {
    if let Ok(view) = crate::documents::attachment::view(&shared.view) {
        shared.events.publish(crate::events::ATTACHMENT, &view);
    }
}

fn failed(reason: ListenReason) -> ListenerStatus {
    ListenerStatus {
        state: ListenState::Failed,
        reason: Some(reason),
        tls_spki_sha256: None,
    }
}

/// Opens the listener: the certificate from the machine key, then the socket.
fn open_for(shared: &Arc<Shared>, wanted: &Wanted) -> (ListenerStatus, Option<Open>) {
    let Some(key) = MachineKeyPair::read(&StateDir::new(shared.view.root())) else {
        return (failed(ListenReason::TlsFailed), None);
    };
    let Ok(config) = tls::server_config(&key, wanted.address, &wanted.hostnames) else {
        return (failed(ListenReason::TlsFailed), None);
    };
    let listener = match TcpListener::bind(SocketAddr::new(wanted.address, wanted.port)) {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
            return (failed(ListenReason::AddressInUse), None);
        }
        Err(_) => return (failed(ListenReason::AddressNotHeld), None),
    };
    if listener.set_nonblocking(true).is_err() {
        return (failed(ListenReason::AddressNotHeld), None);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let serving = Arc::clone(shared);
    let ending = Arc::clone(&stop);
    let accepting = wanted.clone();
    let thread = std::thread::Builder::new()
        .name("fire-server-extra-accept".to_owned())
        .spawn(move || accept(&listener, &serving, &ending, &config, &accepting));
    let Ok(thread) = thread else {
        return (failed(ListenReason::AddressNotHeld), None);
    };
    let status = ListenerStatus {
        state: ListenState::Listening,
        reason: None,
        tls_spki_sha256: Some(tls::spki_sha256(key.public())),
    };
    let open = Open {
        stop,
        thread: Some(thread),
    };
    (status, Some(open))
}

/// Connections being served on the extra listener.
static SERVED: AtomicUsize = AtomicUsize::new(0);

/// One slot of the listener's own cap; dropping it gives the slot back.
struct Slot;

impl Slot {
    fn take() -> Option<Self> {
        SERVED
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |held| {
                (held < MAX_CONNECTIONS).then_some(held + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        SERVED.fetch_sub(1, Ordering::SeqCst);
    }
}

fn accept(
    listener: &TcpListener,
    shared: &Arc<Shared>,
    stop: &AtomicBool,
    config: &Arc<rustls::ServerConfig>,
    wanted: &Wanted,
) {
    while !stop.load(Ordering::SeqCst) && !shared.stopping.load(Ordering::SeqCst) {
        let Ok((stream, _)) = listener.accept() else {
            std::thread::sleep(POLL);
            continue;
        };
        let accepted = Instant::now();
        // Past the cap the connection is closed before its handshake: there is no slot to
        // answer it from.
        let Some(slot) = Slot::take() else {
            drop(stream);
            continue;
        };
        let serving = Arc::clone(shared);
        let config = Arc::clone(config);
        let wanted = wanted.clone();
        let _ = std::thread::Builder::new()
            .name("fire-server-extra-connection".to_owned())
            .spawn(move || {
                let _slot = slot;
                serve(stream, &serving, &config, &wanted, accepted);
            });
    }
}

/// A TLS session over one of the extra listener's sockets.
struct TlsConn(rustls::StreamOwned<rustls::ServerConnection, TcpStream>);

impl Read for TlsConn {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buffer)
    }
}

impl Write for TlsConn {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl Conn for TlsConn {
    fn set_read_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        self.0.sock.set_read_timeout(timeout)
    }

    fn set_write_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        self.0.sock.set_write_timeout(timeout)
    }

    fn set_nonblocking(&self, nonblocking: bool) -> std::io::Result<()> {
        self.0.sock.set_nonblocking(nonblocking)
    }

    fn peek(&self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.0.sock.peek(buffer)
    }

    fn peer_addr(&self) -> std::io::Result<SocketAddr> {
        self.0.sock.peer_addr()
    }

    fn shutdown(&mut self, how: Shutdown) -> std::io::Result<()> {
        if matches!(how, Shutdown::Write | Shutdown::Both) {
            self.0.conn.send_close_notify();
            let _ = self.0.flush();
        }
        self.0.sock.shutdown(how)
    }
}

/// The socket under a TLS handshake, every read and write of it bounded by what is left of one
/// deadline: a client that sends its bytes slowly is not given the time again with each byte.
struct Bounded<'a> {
    sock: &'a mut TcpStream,
    until: Instant,
}

impl Bounded<'_> {
    /// What is left, or `TimedOut` when nothing is.
    fn left(&self) -> std::io::Result<Duration> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        // A zero timeout would mean "wait for ever" to the socket, hence the floor.
        Ok(left.max(Duration::from_millis(1)))
    }
}

impl Read for Bounded<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.sock.set_read_timeout(Some(self.left()?))?;
        self.sock.read(buffer)
    }
}

impl Write for Bounded<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.sock.set_write_timeout(Some(self.left()?))?;
        self.sock.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.sock.flush()
    }
}

/// The TLS handshake, finished by `until` as a whole (D-F19-54). `false`: it was not — too slow,
/// refused, or the client went away — and the connection is to be closed, which gives its slot
/// back.
fn handshaken(
    tls: &mut rustls::StreamOwned<rustls::ServerConnection, TcpStream>,
    until: Instant,
) -> bool {
    while tls.conn.is_handshaking() {
        let mut bounded = Bounded {
            sock: &mut tls.sock,
            until,
        };
        if tls.conn.complete_io(&mut bounded).is_err() {
            return false;
        }
    }
    true
}

/// Serves one connection of the extra listener: the handshake, one request, one answer.
fn serve(
    stream: TcpStream,
    shared: &Arc<Shared>,
    config: &Arc<rustls::ServerConfig>,
    wanted: &Wanted,
    accepted: Instant,
) {
    let Some(data) = &shared.data else {
        return;
    };
    let _ = stream.set_nodelay(true);
    let _ = stream.set_nonblocking(false);
    let Ok(session) = rustls::ServerConnection::new(Arc::clone(config)) else {
        return;
    };
    let mut tls = TlsConn(rustls::StreamOwned::new(session, stream));
    if !handshaken(&mut tls.0, accepted + HANDSHAKE) {
        return;
    }
    let planes = Planes {
        data: true,
        writers: false,
    };
    let request = match read_request(&mut tls, &shared.limits, accepted, planes) {
        Ok(request) => request,
        Err(refusal) if refusal.nothing_was_sent => return,
        Err(refusal) => {
            let error = shared.worded(refusal.error);
            let response = Response::error(&error);
            response.send(&mut tls, &shared.limits);
            drain(&mut tls, &shared.limits);
            return;
        }
    };
    let method = request.verb.as_str();
    if let Err(refusal) = checks(&request, wanted) {
        return refuse_data(&mut tls, shared, method, NO_ROUTE, &refusal, None);
    }
    // The key, always: a launch token or a session opens nothing here, and nobody is keyless.
    let live = fire_router::keys::digests(&StateDir::new(shared.view.root())).unwrap_or_default();
    let Some(proof) = present_key(&request.authorization, &live, None) else {
        return refuse_data(
            &mut tls,
            shared,
            method,
            NO_ROUTE,
            &ApiError::unauthorised(),
            None,
        );
    };
    serve_data(&mut tls, &request, shared, data, &proof);
}

/// The extra listener's own checks, before the key (D-F19-22): the `Host`, then any sign of a
/// browser, then a credential in the address.
fn checks(request: &Request, wanted: &Wanted) -> Result<(), ApiError> {
    let host_ok = match request.host.as_slice() {
        [host] => allowed_host(host, wanted),
        _ => false,
    };
    if !host_ok {
        return Err(ApiError::refused(Reason::HostNotAllowed));
    }
    if !request.origin.is_empty() || !request.fetch_site.is_empty() {
        return Err(ApiError::refused(Reason::OriginNotAllowed));
    }
    guard::check_no_credential_in_address(request)
}

/// `<address>:<port>` (an IPv6 address in brackets) or `<hostname>:<port>` for one of the
/// attachment's host names.
fn allowed_host(host: &str, wanted: &Wanted) -> bool {
    let port = format!(":{}", wanted.port);
    let Some(name) = host
        .to_ascii_lowercase()
        .strip_suffix(&port)
        .map(str::to_owned)
    else {
        return false;
    };
    let address = match wanted.address {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    };
    name == address || wanted.hostnames.contains(&name)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// D-F19-54: a client that trickles its handshake a byte at a time is cut off when the one
    /// deadline is past, not given the time again with each byte, and its slot comes back.
    #[test]
    fn a_trickled_handshake_is_cut_off_at_its_deadline_and_its_slot_comes_back() {
        let key = MachineKeyPair::of([7; 32]);
        let config = tls::server_config(&key, IpAddr::from([127, 0, 0, 1]), &[]).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let trickling = Arc::clone(&stop);
        let client = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            // The start of a TLS record that never ends, one byte each 100 ms.
            let hello = [0x16_u8, 0x03, 0x01, 0x02, 0x00, 0x01, 0x00, 0x01, 0xfc];
            for byte in hello.iter().cycle() {
                if trickling.load(Ordering::SeqCst) || stream.write_all(&[*byte]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let (stream, _) = listener.accept().unwrap();
        let before = SERVED.load(Ordering::SeqCst);
        let slot = Slot::take().unwrap();
        let session = rustls::ServerConnection::new(Arc::clone(&config)).unwrap();
        let mut tls = rustls::StreamOwned::new(session, stream);
        let begun = Instant::now();
        assert!(!handshaken(&mut tls, begun + Duration::from_millis(500)));
        assert!(
            begun.elapsed() < Duration::from_secs(5),
            "the handshake took {:?}",
            begun.elapsed()
        );
        drop(tls);
        drop(slot);
        assert_eq!(SERVED.load(Ordering::SeqCst), before, "the slot came back");
        stop.store(true, Ordering::SeqCst);
        client.join().unwrap();
    }

    #[test]
    fn the_host_is_the_address_and_port_or_a_named_host() {
        let wanted = Wanted {
            address: "10.1.2.3".parse().unwrap_or(IpAddr::from([10, 1, 2, 3])),
            port: 3473,
            hostnames: vec!["node.lab".to_owned()],
        };
        assert!(allowed_host("10.1.2.3:3473", &wanted));
        assert!(allowed_host("NODE.lab:3473", &wanted));
        assert!(!allowed_host("10.1.2.3", &wanted));
        assert!(!allowed_host("10.1.2.3:80", &wanted));
        assert!(!allowed_host("127.0.0.1:3473", &wanted));
        assert!(!allowed_host("other.lab:3473", &wanted));
        let six = Wanted {
            address: "fd00::7".parse().unwrap_or(IpAddr::from([0_u16; 8])),
            port: 4000,
            hostnames: Vec::new(),
        };
        assert!(allowed_host("[fd00::7]:4000", &six));
        assert!(!allowed_host("fd00::7:4000", &six));
    }
}
