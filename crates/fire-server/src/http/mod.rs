// SPDX-License-Identifier: Apache-2.0
//! The HTTP this server speaks (spec F12, D-F12-2).
//!
//! A deliberately small part of HTTP/1.1: a request is a request line and headers and nothing
//! else, a response is a status, a fixed set of headers and a body, and every connection carries
//! exactly one of each. There is no keep-alive, no pipelining, no chunked request and no request
//! body — the parts of the protocol where servers go wrong are the parts this one does not have.

pub(crate) mod request;
pub(crate) mod response;

use std::net::{Shutdown, SocketAddr, TcpStream};
use std::time::Duration;

/// One connection a request is read from and answered on: the loopback socket, or a TLS session
/// over the extra listener's socket (spec F19, D-F19-23). What the request reader, the response
/// writer and the data plane's writer ask of a connection, and nothing more.
pub(crate) trait Conn: std::io::Read + std::io::Write {
    /// How long a read may wait.
    fn set_read_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()>;
    /// How long a write may wait.
    fn set_write_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()>;
    /// Whether a read returns at once when nothing is there.
    fn set_nonblocking(&self, nonblocking: bool) -> std::io::Result<()>;
    /// What the socket holds, left where it is: its end says the client has gone.
    fn peek(&self, buffer: &mut [u8]) -> std::io::Result<usize>;
    /// The client's address.
    fn peer_addr(&self) -> std::io::Result<SocketAddr>;
    /// Closes one side: for TLS, the session's end is said first.
    fn shutdown(&mut self, how: Shutdown) -> std::io::Result<()>;
}

impl Conn for TcpStream {
    fn set_read_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        Self::set_read_timeout(self, timeout)
    }

    fn set_write_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        Self::set_write_timeout(self, timeout)
    }

    fn set_nonblocking(&self, nonblocking: bool) -> std::io::Result<()> {
        Self::set_nonblocking(self, nonblocking)
    }

    fn peek(&self, buffer: &mut [u8]) -> std::io::Result<usize> {
        Self::peek(self, buffer)
    }

    fn peer_addr(&self) -> std::io::Result<SocketAddr> {
        Self::peer_addr(self)
    }

    fn shutdown(&mut self, how: Shutdown) -> std::io::Result<()> {
        Self::shutdown(self, how)
    }
}
