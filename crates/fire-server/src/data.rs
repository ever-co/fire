// SPDX-License-Identifier: Apache-2.0
//! The data plane's two ends on this server's socket (spec F12, D-F12-34 and D-F12-35): the
//! body of a request, read last, and the writer the router answers through.
//!
//! Nothing here decides anything about a request. Which requests reach this module, and in
//! which order they are checked, is `server`'s; what is answered is the router's.

use std::net::Shutdown;

use crate::http::Conn;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fire_router::keys::RunKey;
use fire_router::{ClientStream, Router};

use crate::documents::services::Engines;
use crate::http::response::relay_head;

/// The model endpoint, as it is mounted on a server (spec F11, D-F11-4).
///
/// The router is a library with no listener; mounting it gives `/v1/*` on the socket this
/// server already owns, behind the same checks as the control plane and opened by a
/// data-plane key and nothing else.
pub struct DataPlane {
    /// The router. It reaches engines through its own interface; this crate links nothing
    /// that starts one.
    pub router: Arc<Router>,
    /// The key a run made in memory for its own requests (spec F11, D-F11-9). `None` for
    /// `fire serve`, which has no run.
    pub run_key: Option<RunKey>,
    /// What the control plane is told of the engines behind the router: the instances and
    /// the models, as their owner last saw them. [`crate::NoEngines`] for a server that owns
    /// none.
    pub engines: Arc<dyn Engines>,
}

impl std::fmt::Debug for DataPlane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DataPlane([redacted])")
    }
}

/// Why a body was not read.
pub(crate) enum NoBody {
    /// It did not arrive inside its deadline.
    Late,
    /// The client closed before it had sent what it declared.
    Short,
}

/// Reads a body of exactly `length` bytes, of which `already` arrived with the headers,
/// inside `deadline`. What the client sends past its declared length is not read.
pub(crate) fn read_body(
    stream: &mut dyn Conn,
    already: &[u8],
    length: usize,
    deadline: Duration,
) -> Result<Vec<u8>, NoBody> {
    let until = Instant::now() + deadline;
    let mut body = Vec::with_capacity(length.min(1 << 20));
    body.extend_from_slice(&already[..already.len().min(length)]);
    let mut buffer = [0_u8; 16 * 1024];
    while body.len() < length {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(NoBody::Late);
        }
        if stream
            .set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .is_err()
        {
            return Err(NoBody::Short);
        }
        let want = (length - body.len()).min(buffer.len());
        match stream.read(&mut buffer[..want]) {
            Ok(0) => return Err(NoBody::Short),
            Ok(read) => body.extend_from_slice(&buffer[..read]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Err(NoBody::Late);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Err(NoBody::Short),
        }
    }
    Ok(body)
}

/// A realtime session's connection (spec F11, D-F11-108): the router's writer for a refusal, a
/// `101` of the server's own, and then the connection's bytes each way — what came after the
/// opening's head first.
pub(crate) struct SocketSession<'a> {
    client: SocketClient<'a>,
    pending: Vec<u8>,
}

impl<'a> SocketSession<'a> {
    pub(crate) fn new(stream: &'a mut dyn Conn, write_deadline: Duration, start: &[u8]) -> Self {
        Self {
            client: SocketClient::new(stream, write_deadline),
            pending: start.to_vec(),
        }
    }

    /// The status that was written, for the request log.
    pub(crate) const fn status(&self) -> Option<u16> {
        self.client.status()
    }

    /// Ends the connection.
    pub(crate) fn finish(self) {
        self.client.finish();
    }
}

impl ClientStream for SocketSession<'_> {
    fn begin(
        &mut self,
        status: u16,
        headers: &[(&str, &str)],
        content_length: Option<u64>,
    ) -> std::io::Result<()> {
        self.client.begin(status, headers, content_length)
    }

    fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.client.write(bytes)
    }

    fn is_gone(&mut self) -> bool {
        self.client.is_gone()
    }
}

impl fire_router::ClientSocket for SocketSession<'_> {
    fn read(&mut self, buffer: &mut [u8], wait: Duration) -> std::io::Result<Option<usize>> {
        if !self.pending.is_empty() {
            let count = self.pending.len().min(buffer.len());
            buffer[..count].copy_from_slice(&self.pending[..count]);
            self.pending.drain(..count);
            return Ok(Some(count));
        }
        self.client
            .stream
            .set_read_timeout(Some(wait.max(Duration::from_millis(1))))?;
        match self.client.stream.read(buffer) {
            Ok(read) => Ok(Some(read)),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn send(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.client.send(bytes)
    }
}

impl fire_router::RealtimeClient for SocketSession<'_> {
    fn open(&mut self, accept: &str, protocol: Option<&str>) -> std::io::Result<()> {
        if self.client.status.is_some() {
            return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists));
        }
        self.client.status = Some(101);
        self.client
            .send(&crate::http::response::upgrade_head(accept, protocol))
    }
}

/// The router's writer over one connection (D-F12-35): the status and the headers once, then
/// the body whole or piece by piece, every write inside the write deadline.
pub(crate) struct SocketClient<'a> {
    stream: &'a mut dyn Conn,
    write_deadline: Duration,
    /// The status that went out. `None`: nothing was written.
    status: Option<u16>,
}

impl<'a> SocketClient<'a> {
    pub(crate) fn new(stream: &'a mut dyn Conn, write_deadline: Duration) -> Self {
        Self {
            stream,
            write_deadline,
            status: None,
        }
    }

    /// The status that was written, for the request log.
    pub(crate) const fn status(&self) -> Option<u16> {
        self.status
    }

    /// Ends the answer: the writing side is closed, which is the end of a body that stated
    /// no length.
    pub(crate) fn finish(self) {
        let _ = self.stream.flush();
        let _ = self.stream.shutdown(Shutdown::Write);
    }

    fn send(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.stream.set_write_timeout(Some(self.write_deadline))?;
        self.stream.write_all(bytes)?;
        self.stream.flush()
    }
}

impl ClientStream for SocketClient<'_> {
    fn begin(
        &mut self,
        status: u16,
        headers: &[(&str, &str)],
        content_length: Option<u64>,
    ) -> std::io::Result<()> {
        // An answer has one head. A second would be a second response on the connection.
        if self.status.is_some() {
            return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists));
        }
        self.status = Some(status);
        self.send(&relay_head(status, headers, content_length))
    }

    fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.send(bytes)
    }

    fn is_gone(&mut self) -> bool {
        // A look at the socket that does not wait and takes nothing: its end, or an error,
        // says the client has gone; "nothing there yet" says it has not. Bytes a client sent
        // past its request are left where they are.
        if self.stream.set_nonblocking(true).is_err() {
            return true;
        }
        let mut one = [0_u8; 1];
        let gone = match self.stream.peek(&mut one) {
            Ok(0) => true,
            Ok(_) => false,
            Err(error) => error.kind() != std::io::ErrorKind::WouldBlock,
        };
        let restored = self.stream.set_nonblocking(false).is_ok();
        gone || !restored
    }
}
