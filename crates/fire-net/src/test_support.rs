// SPDX-License-Identifier: Apache-2.0
//! A server inside a test, on the loopback address, that the test scripts.
//!
//! Nothing here ships: the module is built for this crate's own tests and behind the
//! `test-support` feature for the tests of a crate that downloads. It binds `127.0.0.1` and
//! nothing else, on a port the system chooses, speaks plain HTTP/1.1 with one request per
//! connection, and ends when it is dropped.
//!
//! It exists so that the streamed, ranged and redirecting cases of a download are proven
//! against real sockets without a route out of the machine: a test's transport maps the
//! `https` address a pin names to this server.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

/// How long a stalled answer sleeps between looks at whether the server was dropped.
const NAP: Duration = Duration::from_millis(20);

/// What the server answers at one path.
#[derive(Debug, Clone, Default)]
pub struct Route {
    /// The file.
    pub body: Vec<u8>,
    /// The entity tag it is served with, quotes included. Absent: none is sent.
    pub etag: Option<String>,
    /// The modification date it is served with. Absent: none is sent.
    pub last_modified: Option<String>,
    /// Answer with a redirect to this `Location` instead of the file.
    pub redirect: Option<String>,
    /// Answer with this status and no body instead of the file.
    pub status: Option<u16>,
    /// Ignore a range and always send the whole file.
    pub no_ranges: bool,
    /// Declare no length: the end of the connection is the end of the body.
    pub no_length: bool,
    /// Close the connection after this many bytes of the body, whatever was declared.
    pub cut_after: Option<usize>,
    /// Send nothing more after this many bytes of the body, and keep the connection open.
    pub stall_after: Option<usize>,
    /// Send the body in pieces of this many bytes, with this pause after each.
    pub pieces: Option<(usize, Duration)>,
}

/// One request the server saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    /// The path and query that were asked.
    pub path: String,
    /// The `Range` header, as it was sent.
    pub range: Option<String>,
    /// The `If-Range` header, as it was sent.
    pub if_range: Option<String>,
}

type Routes = Arc<Mutex<BTreeMap<String, Route>>>;

/// The server. Dropping it ends it.
pub struct Server {
    address: SocketAddr,
    routes: Routes,
    seen: Arc<Mutex<Vec<Seen>>>,
    stop: Arc<AtomicBool>,
    accepting: Option<JoinHandle<()>>,
}

impl Server {
    /// Starts a server on the loopback address, on a port the system chooses.
    ///
    /// # Panics
    ///
    /// When the loopback address cannot be bound, which a test cannot go on without.
    #[allow(clippy::expect_used, clippy::missing_panics_doc)]
    pub fn start() -> Self {
        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("the loopback address binds");
        let address = listener
            .local_addr()
            .expect("a bound listener has an address");
        let routes: Routes = Arc::default();
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let accepting = {
            let (routes, seen, stop) = (routes.clone(), seen.clone(), stop.clone());
            std::thread::spawn(move || {
                for connection in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(connection) = connection else {
                        continue;
                    };
                    let (routes, seen, stop) = (routes.clone(), seen.clone(), stop.clone());
                    std::thread::spawn(move || {
                        let _ = answer(connection, &routes, &seen, &stop);
                    });
                }
            })
        };
        Self {
            address,
            routes,
            seen,
            stop,
            accepting: Some(accepting),
        }
    }

    /// The port the server listens on.
    pub fn port(&self) -> u16 {
        self.address.port()
    }

    /// The plain `http` address of `path` on this server. `path` begins with `/`.
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    /// Sets what the server answers at `path`.
    pub fn route(&self, path: &str, route: Route) {
        self.routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.to_owned(), route);
    }

    /// Every request the server saw so far, in order.
    pub fn seen(&self) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // The listener is waiting for a connection; one more lets it see the flag.
        let _ = TcpStream::connect(self.address);
        if let Some(accepting) = self.accepting.take() {
            let _ = accepting.join();
        }
    }
}

/// Reads one request and answers it.
fn answer(
    mut connection: TcpStream,
    routes: &Routes,
    seen: &Mutex<Vec<Seen>>,
    stop: &AtomicBool,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(connection.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let Some(path) = line.split_whitespace().nth(1).map(str::to_owned) else {
        return Ok(());
    };
    let mut range = None;
    let mut if_range = None;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "range" => range = Some(value.trim().to_owned()),
                "if-range" => if_range = Some(value.trim().to_owned()),
                _ => {}
            }
        }
    }
    seen.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Seen {
            path: path.clone(),
            range: range.clone(),
            if_range: if_range.clone(),
        });
    let route = routes
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&path)
        .cloned();
    let Some(route) = route else {
        return connection.write_all(&head(404, &[("content-length", "0".to_owned())]));
    };
    if let Some(status) = route.status {
        return connection.write_all(&head(status, &[("content-length", "0".to_owned())]));
    }
    if let Some(location) = &route.redirect {
        return connection.write_all(&head(
            302,
            &[
                ("location", location.clone()),
                ("content-length", "0".to_owned()),
            ],
        ));
    }
    send_file(
        &mut connection,
        &route,
        range.as_deref(),
        if_range.as_deref(),
        stop,
    )
}

/// Sends the file of a route, or the part of it a range asks for.
fn send_file(
    connection: &mut TcpStream,
    route: &Route,
    range: Option<&str>,
    if_range: Option<&str>,
    stop: &AtomicBool,
) -> std::io::Result<()> {
    let still_that_file = if_range.is_none_or(|validator| {
        route.etag.as_deref() == Some(validator)
            || route.last_modified.as_deref() == Some(validator)
    });
    let from = range
        .filter(|_| !route.no_ranges && still_that_file)
        .and_then(|range| {
            range
                .strip_prefix("bytes=")?
                .strip_suffix('-')?
                .parse::<usize>()
                .ok()
        });
    let total = route.body.len();
    if from.is_some_and(|from| from >= total) {
        return connection.write_all(&head(
            416,
            &[
                ("content-range", format!("bytes */{total}")),
                ("content-length", "0".to_owned()),
            ],
        ));
    }
    let body = &route.body[from.unwrap_or(0)..];
    let mut headers: Vec<(&str, String)> = Vec::new();
    if let Some(etag) = &route.etag {
        headers.push(("etag", etag.clone()));
    }
    if let Some(date) = &route.last_modified {
        headers.push(("last-modified", date.clone()));
    }
    if !route.no_ranges {
        headers.push(("accept-ranges", "bytes".to_owned()));
    }
    if let Some(from) = from {
        headers.push((
            "content-range",
            format!("bytes {from}-{}/{total}", total - 1),
        ));
    }
    if !route.no_length {
        headers.push(("content-length", body.len().to_string()));
    }
    connection.write_all(&head(if from.is_some() { 206 } else { 200 }, &headers))?;

    let (piece, pause) = route.pieces.unwrap_or((body.len().max(1), Duration::ZERO));
    let mut sent = 0;
    for part in body.chunks(piece.max(1)) {
        for (limit, stall) in [(route.cut_after, false), (route.stall_after, true)] {
            let Some(limit) = limit else { continue };
            if sent + part.len() > limit {
                connection.write_all(&part[..limit.saturating_sub(sent)])?;
                connection.flush()?;
                while stall && !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(NAP);
                }
                return Ok(());
            }
        }
        connection.write_all(part)?;
        connection.flush()?;
        sent += part.len();
        if !pause.is_zero() {
            std::thread::sleep(pause);
        }
    }
    Ok(())
}

/// A status line and headers. Every answer closes its connection.
fn head(status: u16, headers: &[(&str, String)]) -> Vec<u8> {
    let mut text = format!("HTTP/1.1 {status} Scripted\r\nconnection: close\r\n");
    for (name, value) in headers {
        text.push_str(name);
        text.push_str(": ");
        text.push_str(value);
        text.push_str("\r\n");
    }
    text.push_str("\r\n");
    text.into_bytes()
}
