// SPDX-License-Identifier: Apache-2.0
//! The listener (spec F18, D-F18-17, D-F18-21): the standard library's sockets and a header
//! parser, as Fire's own server is. TLS ends at the ingress in front of it.
//!
//! Two routes: `POST /v1/rows` and `GET /v1/health`. One header is read besides the body's type
//! and length — the address the ingress appended last to `X-Forwarded-For`, for the rate limit —
//! and it is never kept. The log has one line per request: route, status, counts.

use std::fmt::Write as _;
use std::io::{self, Read as _, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fire_types::Timestamp;
use fire_types::telemetry::{
    EnvelopeRefusal, RowRefusal, ShareAccepted, ShareAnswer, ShareRefusal, ShareRefusalError,
    ShareRejected,
};
use serde_json::{Value, json};

use crate::contract::{BODY_MAX, HEALTH_PATH, ROWS_PATH};
use crate::limit::RateLimit;
use crate::store::IngestStore;
use crate::validate::{self, Releases};

/// The most a request's head may be, in bytes.
const HEAD_MAX: usize = 16 * 1024;

/// How long one connection may take to send its request.
const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Everything one ingest works with.
pub struct Ingest {
    /// Its volume.
    pub store: IngestStore,
    /// The releases it checks against.
    pub releases: Releases,
    /// The rate limit per sender.
    pub limit: RateLimit,
    /// The licence a completed row is given under.
    pub licence: String,
    /// The clock: what day a row is received on.
    pub clock: Box<dyn Fn() -> Timestamp + Send + Sync>,
    /// Where the one line per request goes.
    pub log: Mutex<Box<dyn Write + Send>>,
}

impl std::fmt::Debug for Ingest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ingest")
            .field("store", &self.store)
            .field("releases", &self.releases)
            .finish_non_exhaustive()
    }
}

/// An answer: the status, the body, and `Retry-After` when one is said.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    /// The status.
    pub status: u16,
    /// The JSON body.
    pub body: Value,
    /// Seconds to wait, for a `429`.
    pub retry_after: Option<u64>,
}

fn refusal(status: u16, code: EnvelopeRefusal) -> Reply {
    Reply {
        status,
        body: serde_json::to_value(ShareRefusal {
            error: ShareRefusalError { code },
        })
        .unwrap_or(Value::Null),
        retry_after: None,
    }
}

impl Ingest {
    /// Answers one request. `sender` is used for the rate limit and nothing else.
    pub fn handle(
        &self,
        method: &str,
        path: &str,
        content_type: Option<&str>,
        body: &[u8],
        sender: IpAddr,
    ) -> Reply {
        let reply = match (method, path) {
            ("POST", ROWS_PATH) => self.rows(content_type, body, sender),
            ("GET", HEALTH_PATH) => Reply {
                status: 200,
                body: json!({ "status": "ok" }),
                retry_after: None,
            },
            (_, ROWS_PATH | HEALTH_PATH) => Reply {
                status: 405,
                body: json!({ "error": { "code": "METHOD_NOT_ALLOWED" } }),
                retry_after: None,
            },
            _ => Reply {
                status: 404,
                body: json!({ "error": { "code": "NOT_FOUND" } }),
                retry_after: None,
            },
        };
        self.log_line(path, &reply);
        reply
    }

    fn rows(&self, content_type: Option<&str>, body: &[u8], sender: IpAddr) -> Reply {
        let json = content_type.is_some_and(|kind| {
            kind.split(';')
                .next()
                .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"))
        });
        if !json {
            return refusal(400, EnvelopeRefusal::EnvelopeInvalid);
        }
        if body.len() > BODY_MAX {
            return refusal(413, EnvelopeRefusal::BodyTooLarge);
        }
        let envelope = match validate::envelope(body, &self.releases) {
            Ok(envelope) => envelope,
            Err(code) => return refusal(400, code),
        };
        let now = (self.clock)();
        let seconds = u64::try_from(now.unix_millis() / 1000).unwrap_or(0);
        let rows = u32::try_from(envelope.rows.len()).unwrap_or(u32::MAX);
        if let Err(wait) = self
            .limit
            .take(sender, rows, seconds / 3600, seconds % 3600)
        {
            let mut reply = refusal(429, EnvelopeRefusal::RateLimited);
            reply.retry_after = Some(wait);
            return reply;
        }
        let Some(facts) = self.releases.find(envelope.kb) else {
            return refusal(400, EnvelopeRefusal::KbReleaseUnknown);
        };
        let day: String = now.to_string().chars().take(10).collect();
        let mut answer = ShareAnswer::default();
        let mut keep = Vec::new();
        let mut kept_at = Vec::new();
        for (index, sent) in envelope.rows.iter().enumerate() {
            let index = u32::try_from(index).unwrap_or(u32::MAX);
            match validate::row(sent, facts, &day, &self.licence) {
                Ok(row) => {
                    kept_at.push((index, row.row_id.clone()));
                    keep.push(row);
                }
                Err(code) => answer.rejected.push(ShareRejected { index, code }),
            }
        }
        let Ok(duplicates) = self.store.keep(&day, &keep) else {
            return refusal(503, EnvelopeRefusal::Unavailable);
        };
        for ((index, row_id), duplicate) in kept_at.into_iter().zip(duplicates) {
            if duplicate {
                answer.rejected.push(ShareRejected {
                    index,
                    code: RowRefusal::Duplicate,
                });
            } else {
                answer.accepted.push(ShareAccepted { index, row_id });
            }
        }
        answer.rejected.sort_by_key(|rejected| rejected.index);
        Reply {
            status: 200,
            body: serde_json::to_value(&answer).unwrap_or(Value::Null),
            retry_after: None,
        }
    }

    /// One line: the route as the table names it, the status and the counts. Never an address,
    /// never a header.
    fn log_line(&self, path: &str, reply: &Reply) {
        let route = match path {
            ROWS_PATH | HEALTH_PATH => path,
            _ => "other",
        };
        let count = |key: &str| reply.body[key].as_array().map_or(0, std::vec::Vec::len);
        let line = json!({
            "route": route,
            "status": reply.status,
            "accepted": count("accepted"),
            "rejected": count("rejected"),
        });
        if let Ok(mut log) = self.log.lock() {
            let _ = writeln!(log, "{line}");
        }
    }
}

/// Serves `listener` until `stop` is set, one thread per connection.
pub fn serve(listener: &TcpListener, ingest: &Arc<Ingest>, stop: &AtomicBool) -> io::Result<()> {
    listener.set_nonblocking(true)?;
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, peer)) => {
                let ingest = Arc::clone(ingest);
                std::thread::spawn(move || {
                    let _ = connection(stream, peer.ip(), &ingest);
                });
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                std::thread::park_timeout(Duration::from_millis(20));
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// One request on one connection, then the connection is closed.
fn connection(mut stream: TcpStream, peer: IpAddr, ingest: &Ingest) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    stream.set_write_timeout(Some(READ_TIMEOUT))?;
    let mut buffer = Vec::with_capacity(4096);
    let mut chunk = [0_u8; 4096];
    let head_end = loop {
        if let Some(end) = find(&buffer, b"\r\n\r\n") {
            break end + 4;
        }
        if buffer.len() > HEAD_MAX {
            return write(&mut stream, &refusal(400, EnvelopeRefusal::EnvelopeInvalid));
        }
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut request = httparse::Request::new(&mut headers);
    if !matches!(
        request.parse(&buffer[..head_end]),
        Ok(httparse::Status::Complete(_))
    ) {
        return write(&mut stream, &refusal(400, EnvelopeRefusal::EnvelopeInvalid));
    }
    let method = request.method.unwrap_or_default().to_owned();
    let path = request.path.unwrap_or_default().to_owned();
    let header = |name: &str| {
        request
            .headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case(name))
            .and_then(|header| std::str::from_utf8(header.value).ok())
            .map(str::to_owned)
    };
    let content_type = header("content-type");
    let length = header("content-length").and_then(|length| length.trim().parse::<usize>().ok());
    // The address the ingress appended last; the socket's when there is no ingress (loopback).
    let sender = header("x-forwarded-for")
        .and_then(|list| {
            list.rsplit(',')
                .next()
                .and_then(|last| last.trim().parse().ok())
        })
        .unwrap_or(peer);
    let mut body = buffer[head_end..].to_vec();
    if method == "POST" {
        let Some(length) = length else {
            return write(&mut stream, &refusal(400, EnvelopeRefusal::EnvelopeInvalid));
        };
        if length > BODY_MAX {
            let reply = refusal(413, EnvelopeRefusal::BodyTooLarge);
            ingest.log_line(&path, &reply);
            return write(&mut stream, &reply);
        }
        while body.len() < length {
            let read = stream.read(&mut chunk)?;
            if read == 0 {
                return Ok(());
            }
            body.extend_from_slice(&chunk[..read]);
        }
        body.truncate(length);
    }
    let reply = ingest.handle(&method, &path, content_type.as_deref(), &body, sender);
    write(&mut stream, &reply)
}

fn write(stream: &mut TcpStream, reply: &Reply) -> io::Result<()> {
    let body = reply.body.to_string();
    let reason = match reply.status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Content Too Large",
        429 => "Too Many Requests",
        _ => "Service Unavailable",
    };
    let mut head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n",
        reply.status,
        body.len()
    );
    if let Some(wait) = reply.retry_after {
        let _ = write!(head, "Retry-After: {wait}\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
