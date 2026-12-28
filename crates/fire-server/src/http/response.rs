// SPDX-License-Identifier: Apache-2.0
//! Writing a response, and the headers every one carries (spec F12, D-F12-8 and D-F12-17).
//!
//! There is one place a response's headers are written, so there is one place to read to know
//! that no response of this server can be borrowed by another page: nothing here ever writes an
//! `Access-Control-*` header, and every response says it must not be cached, sniffed, embedded
//! or framed. Every response also says `Connection: close`: one request per connection, so there
//! is never a second request on a connection to disagree about.

use std::fmt::Write as _;
use std::net::Shutdown;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::error::ApiError;
use crate::limits::Limits;

/// The headers of D-F12-8, on every response whatever its status.
const FIXED_HEADERS: &str = "Cache-Control: no-store\r\n\
     X-Content-Type-Options: nosniff\r\n\
     Cross-Origin-Resource-Policy: same-origin\r\n";

/// The content-security policy of every document: nothing may run, load or frame it.
const DOCUMENT_POLICY: &str = "default-src 'none'; frame-ancestors 'none'";

/// The headers after the policy, the same on every answer.
const CLOSING_HEADERS: &str = "Referrer-Policy: no-referrer\r\nConnection: close\r\n";

/// The media type of every document.
const JSON: &str = "application/json; charset=utf-8";
/// The media type of the event stream.
const EVENT_STREAM: &str = "text/event-stream; charset=utf-8";

/// One complete response: a status and a JSON document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Response {
    status: u16,
    body: Vec<u8>,
    /// The method the path does answer, for a refusal of another one.
    allow: Option<&'static str>,
    /// For a file of the page: its media type, and the page's policy (D-F12-53).
    page: Option<&'static str>,
    /// For `/health` asked with a challenge: the proof (D-F12-75).
    proof: Option<String>,
    /// For a document of another media type than JSON (spec F18). `None`: JSON.
    media: Option<&'static str>,
}

impl Response {
    /// A document with a status.
    pub(crate) fn json(status: u16, document: &impl Serialize) -> Self {
        // A document that cannot be serialised is a bug in a type of ours; the caller gets the
        // fixed failure rather than half a body.
        match serde_json::to_vec(document) {
            Ok(mut body) => {
                body.push(b'\n');
                Self {
                    status,
                    body,
                    allow: None,
                    page: None,
                    proof: None,
                    media: None,
                }
            }
            Err(_) => Self::error(&ApiError::failed()),
        }
    }

    /// A stored document with a status: the bytes as they are, and the newline every body ends
    /// with. Nothing here reads them.
    pub(crate) fn stored(status: u16, mut body: Vec<u8>) -> Self {
        body.push(b'\n');
        Self {
            status,
            body,
            allow: None,
            page: None,
            proof: None,
            media: None,
        }
    }

    /// A refusal: the error document with the failure's own status.
    pub(crate) fn error(error: &ApiError) -> Self {
        let mut body = serde_json::to_vec(&error.document()).unwrap_or_else(|_| {
            br#"{"error":{"code":"failed","exit_code":1,"message":"the server failed to answer this request"}}"#.to_vec()
        });
        body.push(b'\n');
        Self {
            status: error.status(),
            body,
            allow: None,
            page: None,
            proof: None,
            media: None,
        }
    }

    /// A status and nothing else: no body, and so no media type (Q-F12-2).
    pub(crate) const fn empty(status: u16) -> Self {
        Self {
            status,
            body: Vec::new(),
            allow: None,
            page: None,
            proof: None,
            media: None,
        }
    }

    /// The same response naming the method the path does answer.
    #[must_use]
    pub(crate) const fn allowing(mut self, method: &'static str) -> Self {
        self.allow = Some(method);
        self
    }

    /// Text of another media type than JSON, with the policy of every document (spec F18:
    /// the scrapers' format, JSON lines). Its media type is written where a document's is.
    pub(crate) fn text(status: u16, media_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            body,
            allow: None,
            page: None,
            proof: None,
            media: Some(media_type),
        }
    }

    /// A file of the page, with its media type and the page's content-security policy.
    pub(crate) fn page(media_type: &'static str, bytes: &'static [u8]) -> Self {
        Self {
            status: 200,
            body: bytes.to_vec(),
            allow: None,
            page: Some(media_type),
            proof: None,
            media: None,
        }
    }

    /// The same answer, carrying the proof that this server holds the admin token (D-F12-75).
    #[must_use]
    pub(crate) fn proving(mut self, proof: String) -> Self {
        self.proof = Some(proof);
        self
    }

    /// The status.
    pub(crate) const fn status(&self) -> u16 {
        self.status
    }

    /// The bytes that go on the wire.
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        // A document always has a body; a response with none states no media type.
        let media = match self.page {
            Some(media_type) => format!("Content-Type: {media_type}\r\n"),
            None if self.body.is_empty() => String::new(),
            None => format!("Content-Type: {}\r\n", self.media.unwrap_or(JSON)),
        };
        let policy = if self.page.is_some() {
            format!(
                "Content-Security-Policy: {}\r\nCross-Origin-Opener-Policy: same-origin\r\n",
                crate::page::PAGE_POLICY
            )
        } else {
            format!("Content-Security-Policy: {DOCUMENT_POLICY}\r\n")
        };
        let mut head = format!(
            "HTTP/1.1 {} {}\r\n{media}Content-Length: {}\r\n{FIXED_HEADERS}{policy}{CLOSING_HEADERS}",
            self.status,
            phrase(self.status),
            self.body.len(),
        );
        if let Some(proof) = &self.proof {
            head.push_str(crate::identity::PROOF_HEADER);
            head.push_str(": ");
            head.push_str(proof);
            head.push_str("\r\n");
        }
        if self.status == 401 {
            // Says how to authenticate and nothing about what was wrong (D-F12-11).
            head.push_str("WWW-Authenticate: Bearer\r\n");
        }
        if let Some(method) = self.allow {
            head.push_str("Allow: ");
            head.push_str(method);
            head.push_str("\r\n");
        }
        head.push_str("\r\n");
        let mut bytes = head.into_bytes();
        bytes.extend_from_slice(&self.body);
        bytes
    }

    /// Writes the response and closes the writing side.
    pub(crate) fn send(&self, stream: &mut dyn crate::http::Conn, limits: &Limits) {
        let _ = stream.set_write_timeout(Some(limits.write_deadline));
        let _ = stream.write_all(&self.to_bytes());
        let _ = stream.flush();
        let _ = stream.shutdown(Shutdown::Write);
    }
}

/// The head of an answer of the data plane, whose status, media type and body are the
/// router's or the engine's (D-F12-35). The fixed headers are added here, as on every response,
/// and `Connection: close`: a body with no stated length ends when the connection does.
///
/// The headers handed in are the router's closed list. They are written as given, except that
/// one that would grant another origin access, one this server sets itself, and one whose name
/// or value could carry a second header are left out: this module is the one place a response's
/// headers are written, and it does not trust what it is handed with that.
/// The head of a WebSocket opening's answer (RFC 6455 §4.2.2): the upgrade, the accept, the
/// sub-protocol the engine chose, and the fixed headers but `Connection: close` — the
/// connection is the session now (spec F11, D-F11-108).
pub(crate) fn upgrade_head(accept: &str, protocol: Option<&str>) -> Vec<u8> {
    let plain = |text: &str| !text.is_empty() && !text.chars().any(char::is_control);
    let mut head = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\nFire-Source: engine\r\n"
    );
    if let Some(protocol) = protocol.filter(|protocol| plain(protocol)) {
        let _ = write!(head, "Sec-WebSocket-Protocol: {protocol}\r\n");
    }
    head.push_str(FIXED_HEADERS);
    head.push_str("Referrer-Policy: no-referrer\r\n\r\n");
    head.into_bytes()
}

pub(crate) fn relay_head(
    status: u16,
    headers: &[(&str, &str)],
    content_length: Option<u64>,
) -> Vec<u8> {
    let mut head = format!("HTTP/1.1 {status} {}\r\n", phrase(status));
    let ours = [
        "content-length",
        "connection",
        "transfer-encoding",
        "cache-control",
        "x-content-type-options",
        "cross-origin-resource-policy",
        "content-security-policy",
        "referrer-policy",
    ];
    for (name, value) in headers {
        let lower = name.to_ascii_lowercase();
        let plain = |text: &str| !text.is_empty() && !text.chars().any(char::is_control);
        if !plain(name)
            || !plain(value)
            || name.contains([':', ' '])
            || lower.starts_with("access-control-")
            || ours.contains(&lower.as_str())
        {
            continue;
        }
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    if let Some(length) = content_length {
        let _ = write!(head, "Content-Length: {length}\r\n");
    }
    if status == 401 {
        head.push_str("WWW-Authenticate: Bearer\r\n");
    }
    head.push_str(FIXED_HEADERS);
    let _ = write!(head, "Content-Security-Policy: {DOCUMENT_POLICY}\r\n");
    head.push_str(CLOSING_HEADERS);
    head.push_str("\r\n");
    head.into_bytes()
}

/// The head of an event stream: no length, because it ends when the server says so.
pub(crate) fn stream_head() -> Vec<u8> {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {EVENT_STREAM}\r\n{FIXED_HEADERS}\
         Content-Security-Policy: {DOCUMENT_POLICY}\r\n{CLOSING_HEADERS}\r\n"
    )
    .into_bytes()
}

/// Reads and throws away what the client is still sending, within the limits.
///
/// A server that closes a socket with unread bytes in it makes the system reset the connection,
/// and the client may then see the reset instead of the refusal that was just written. So after
/// a refusal the rest of the request is read into nothing — up to a ceiling and a deadline, so
/// that this courtesy cannot itself be used to hold a connection.
pub(crate) fn drain(stream: &mut dyn crate::http::Conn, limits: &Limits) {
    let deadline = Instant::now() + limits.drain_deadline;
    let mut scratch = [0_u8; 8 * 1024];
    let mut drained: u64 = 0;
    while drained < limits.drain_bytes {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        if stream
            .set_read_timeout(Some(remaining.max(Duration::from_millis(1))))
            .is_err()
        {
            break;
        }
        match stream.read(&mut scratch) {
            Ok(0) | Err(_) => break,
            Ok(read) => drained += read as u64,
        }
    }
}

/// The reason phrase of the statuses this server sends.
const fn phrase(status: u16) -> &'static str {
    match status {
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        _ => "Status",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Reason;

    fn text(response: &Response) -> String {
        String::from_utf8(response.to_bytes()).unwrap()
    }

    #[test]
    fn every_response_carries_the_fixed_headers_and_never_a_cors_one() {
        let responses = [
            Response::json(200, &serde_json::json!({"ok": true})),
            Response::error(&ApiError::unauthorised()),
            Response::error(&ApiError::refused(Reason::OriginNotAllowed)),
            Response::error(&ApiError::failed()),
        ];
        for response in &responses {
            let text = text(response).to_lowercase();
            for header in [
                "cache-control: no-store",
                "x-content-type-options: nosniff",
                "cross-origin-resource-policy: same-origin",
                "content-security-policy: default-src 'none'; frame-ancestors 'none'",
                "referrer-policy: no-referrer",
                "connection: close",
                "content-type: application/json; charset=utf-8",
            ] {
                assert!(text.contains(header), "missing `{header}`");
            }
            assert!(!text.contains("access-control-"));
        }
        let head = String::from_utf8(stream_head()).unwrap().to_lowercase();
        assert!(head.contains("content-type: text/event-stream"));
        assert!(head.contains("cache-control: no-store"));
        assert!(!head.contains("access-control-"));
        assert!(!head.contains("content-length"));
    }

    #[test]
    fn the_length_is_the_bodys_and_the_body_ends_with_a_newline() {
        let response = Response::json(200, &serde_json::json!({"a": 1}));
        let text = text(&response);
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        assert_eq!(body, "{\"a\":1}\n");
        assert!(head.contains(&format!("Content-Length: {}", body.len())));
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"));
    }

    #[test]
    fn only_an_unauthorised_answer_says_how_to_authenticate() {
        assert!(
            text(&Response::error(&ApiError::unauthorised()))
                .contains("WWW-Authenticate: Bearer\r\n")
        );
        assert!(!text(&Response::error(&ApiError::not_found())).contains("WWW-Authenticate"));
    }

    #[test]
    fn every_status_the_server_sends_has_a_phrase() {
        for reason in Reason::ALL {
            let status = ApiError::refused(reason).status();
            assert_ne!(phrase(status), "Status", "{status}");
        }
        for status in [200, 201, 202, 401, 404, 409, 500, 501, 503] {
            assert_ne!(phrase(status), "Status", "{status}");
        }
    }
}
