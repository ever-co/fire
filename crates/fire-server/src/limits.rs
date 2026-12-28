// SPDX-License-Identifier: Apache-2.0
//! Every limit of the server, with its name and its default (spec F12, D-F12-16).
//!
//! A local process, or a web page through the browser, can open a socket to this server without
//! asking anyone. So everything a caller can make the server spend — memory for a header block,
//! a thread for a connection, a slot for a stream, time waiting for bytes that never come — has a
//! ceiling here, and each ceiling has a test. `fire serve` uses the defaults and has no flag for
//! any of them; the fields are public so that a test can shorten a deadline, not so that an
//! install can lift a limit.

use std::time::Duration;

/// The ceilings of one server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Connections served at once. The next one is answered `overloaded` and closed.
    pub max_connections: usize,
    /// The request line and every header together, in bytes. This is the size of the one buffer a
    /// request is read into, so a request cannot make the server allocate more.
    pub max_header_bytes: usize,
    /// Header lines in one request.
    pub max_headers: usize,
    /// The request body, in bytes. Zero: no route of this milestone reads a body, so a request
    /// that declares one is refused from its headers and the body is never buffered. Raising this
    /// number does not make the server read a body; the first route that takes one does that.
    pub max_body_bytes: u64,
    /// The body of a writing route of the control plane, in bytes (D-F12-56). Only a server
    /// with a `Host` has writing routes; without one, `max_body_bytes` is the ceiling of every
    /// request, as in M4. Judged from `Content-Length` before the token, so a caller without one
    /// cannot make the server hold more.
    pub max_command_bytes: u64,
    /// From the end of a writing request's header block to the last byte of its body
    /// (D-F12-56, check 10w).
    pub body_deadline: Duration,
    /// From accepting a connection to the end of its header block. One deadline for the whole
    /// block, so that a client cannot hold a connection by sending a byte now and then.
    pub header_deadline: Duration,
    /// One write to the client. A reader that stopped reading is dropped when it passes.
    pub write_deadline: Duration,
    /// Event streams open at once. Smaller than `max_connections`, so that streams alone cannot
    /// fill the server.
    pub max_streams: usize,
    /// How long one event stream stays open before the server ends it.
    pub stream_lifetime: Duration,
    /// How long an event stream may be silent before a comment line is sent.
    pub heartbeat: Duration,
    /// How long a launch token can be exchanged for a session.
    pub launch_ttl: Duration,
    /// Launch tokens outstanding at once. Minting one more drops the oldest.
    pub max_launch_tokens: usize,
    /// How long a session lasts.
    pub session_ttl: Duration,
    /// Sessions live at once. Opening one more drops the oldest.
    pub max_sessions: usize,
    /// After a refusal, how much of what the client is still sending is read and thrown away, so
    /// that the refusal reaches the client instead of a connection reset.
    pub drain_bytes: u64,
    /// For how long that draining may go on.
    pub drain_deadline: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_connections: 32,
            max_header_bytes: 8 * 1024,
            max_headers: 48,
            max_body_bytes: 0,
            max_command_bytes: 16 * 1024,
            body_deadline: Duration::from_secs(10),
            header_deadline: Duration::from_secs(5),
            write_deadline: Duration::from_secs(10),
            max_streams: 8,
            stream_lifetime: Duration::from_mins(15),
            heartbeat: Duration::from_secs(15),
            launch_ttl: Duration::from_secs(60),
            max_launch_tokens: 8,
            session_ttl: Duration::from_hours(12),
            max_sessions: 16,
            drain_bytes: 1024 * 1024,
            drain_deadline: Duration::from_secs(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_table_of_the_spec() {
        let limits = Limits::default();
        assert_eq!(limits.max_connections, 32);
        assert_eq!(limits.max_header_bytes, 8192);
        assert_eq!(limits.max_headers, 48);
        assert_eq!(limits.max_body_bytes, 0);
        assert_eq!(limits.max_command_bytes, 16_384);
        assert_eq!(limits.body_deadline, Duration::from_secs(10));
        assert_eq!(limits.header_deadline, Duration::from_secs(5));
        assert_eq!(limits.write_deadline, Duration::from_secs(10));
        assert_eq!(limits.max_streams, 8);
        assert_eq!(limits.stream_lifetime.as_secs(), 900);
        assert_eq!(limits.heartbeat, Duration::from_secs(15));
        assert_eq!(limits.launch_ttl, Duration::from_secs(60));
        assert_eq!(limits.max_launch_tokens, 8);
        assert_eq!(limits.session_ttl.as_secs(), 43_200);
        assert_eq!(limits.max_sessions, 16);
    }

    #[test]
    fn streams_alone_cannot_fill_the_server() {
        let limits = Limits::default();
        assert!(limits.max_streams < limits.max_connections);
    }
}
