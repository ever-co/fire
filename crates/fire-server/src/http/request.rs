// SPDX-License-Identifier: Apache-2.0
//! Reading one request, inside its limits (spec F12, D-F12-16).
//!
//! A request is read into **one buffer of a fixed size**, with **one deadline** for the whole
//! header block. Those two numbers are the whole of what a caller can make this function spend,
//! whatever it sends and however slowly. Nothing past the header block is ever read here. On the
//! control plane a request that declares more body than any route of this server takes is
//! refused from its headers alone (check 3): with no `Host` mounted that is any body at all, as
//! in M4; with one, more than `max_command_bytes` (D-F12-56). A body a writing route takes is
//! read later, after the token and the route (`server`).
//!
//! The parser is `httparse`; this module only decides when to stop reading and which headers the
//! checks need. It keeps the values of exactly those headers and drops the rest.

use std::time::{Duration, Instant};

use crate::error::{ApiError, Reason};
use crate::limits::Limits;

/// The request methods the server tells apart.
///
/// Only two are ever served. The others are named so that a refusal and the request log can say
/// which one arrived without repeating a string the client sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verb {
    Get,
    Post,
    Head,
    Put,
    Patch,
    Delete,
    Options,
    /// Anything else. Never echoed.
    Other,
}

impl Verb {
    fn parse(method: &str) -> Self {
        match method {
            "GET" => Self::Get,
            "POST" => Self::Post,
            "HEAD" => Self::Head,
            "PUT" => Self::Put,
            "PATCH" => Self::Patch,
            "DELETE" => Self::Delete,
            "OPTIONS" => Self::Options,
            _ => Self::Other,
        }
    }

    /// The method for the request log: a fixed word, never the client's own.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Head => "HEAD",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Options => "OPTIONS",
            Self::Other => "-",
        }
    }
}

/// What the checks read of one request.
///
/// A header that may legitimately appear once is kept as every value that was sent, so that the
/// check — not the reader — decides what two of them mean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) verb: Verb,
    /// The request target up to the first `?`. Compared with the route table byte for byte.
    pub(crate) path: String,
    /// What follows the first `?`, when there is one.
    pub(crate) query: Option<String>,
    pub(crate) host: Vec<String>,
    pub(crate) origin: Vec<String>,
    pub(crate) fetch_site: Vec<String>,
    pub(crate) authorization: Vec<String>,
    /// The length of the body the request declares. `None`: it declares none. Only a request
    /// of the data plane gets this far with one above nought (D-F12-34).
    pub(crate) content_length: Option<u64>,
    /// The body's media type, as stated. Read for the data plane only, where it crosses to
    /// the engine by a closed list (spec F11, D-F11-16).
    pub(crate) content_type: Option<String>,
    /// Every `Content-Type` of a request of the control plane, as sent: a writing route reads
    /// it as a closed word (D-F12-56, check 11w).
    pub(crate) media_types: Vec<String>,
    /// Every `Idempotency-Key` of a request of the control plane, as sent (D-F12-61).
    pub(crate) idempotency_keys: Vec<String>,
    /// Every `Fire-Challenge` of a request of the control plane, as sent (D-F12-75).
    pub(crate) challenges: Vec<String>,
    /// What the client accepts, as stated. As `content_type`.
    pub(crate) accept: Option<String>,
    /// A WebSocket opening's headers, on the data plane (spec F11, D-F11-108). Empty unless
    /// the request states them.
    pub(crate) websocket: WebSocketOpening,
    /// What arrived after the header block in the same reads: the beginning of the body, or
    /// nothing. Never looked at before the request is authenticated and routed.
    pub(crate) body_start: Vec<u8>,
}

impl Request {
    /// Keeps a header of the data plane's: the two that cross to an engine (spec F11, D-F11-16),
    /// and a WebSocket opening's. One that is not text is not kept.
    fn read_data_header(&mut self, name: &str, value: Option<String>) {
        if name.eq_ignore_ascii_case("content-type") {
            self.content_type = value;
        } else if name.eq_ignore_ascii_case("accept") {
            self.accept = value;
        } else {
            self.websocket.read(name, value);
        }
    }
}

/// A WebSocket opening's headers (RFC 6455 §4.1), as stated; an extension is never read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct WebSocketOpening {
    pub(crate) upgrade: Option<String>,
    pub(crate) connection: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) key: Option<String>,
    pub(crate) protocols: Option<String>,
}

impl WebSocketOpening {
    /// Keeps `value` when `name` is one of the opening's headers.
    fn read(&mut self, name: &str, value: Option<String>) {
        let kept = [
            ("upgrade", &mut self.upgrade),
            ("connection", &mut self.connection),
            ("sec-websocket-version", &mut self.version),
            ("sec-websocket-key", &mut self.key),
            ("sec-websocket-protocol", &mut self.protocols),
        ]
        .into_iter()
        .find(|(header, _)| name.eq_ignore_ascii_case(header));
        if let Some((_, field)) = kept {
            *field = value;
        }
    }

    /// The client's key, when the headers make a WebSocket opening of version 13 and the key is
    /// sixteen bytes in base 64.
    pub(crate) fn key(&self) -> Option<&str> {
        let upgrade = self
            .upgrade
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case("websocket"));
        let connection = self.connection.as_deref().is_some_and(|value| {
            value
                .split(',')
                .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
        });
        let key = self.key.as_deref().filter(|key| {
            key.len() == 24
                && key.ends_with("==")
                && key[..22]
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/')
        });
        (upgrade && connection && self.version.as_deref() == Some("13"))
            .then_some(key)
            .flatten()
    }
}

/// The first segment of the data plane's paths (spec F12, D-F12-32).
const DATA_PLANE: &str = "/v1";

/// Whether `path` is on the data plane: `/v1` itself, or something under it. This is the one
/// thing read from a path before the token, and all that is read of it: which plane it is.
pub(crate) fn is_data_plane(path: &str) -> bool {
    path.strip_prefix(DATA_PLANE)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A refusal made while reading.
#[derive(Debug)]
pub(crate) struct ReadRefusal {
    pub(crate) error: ApiError,
    /// The method, when the request line got that far, for the request log.
    pub(crate) verb: Option<Verb>,
    /// The client closed the connection without sending a byte. That is not a request: a
    /// browser opens connections it never uses, and there is nobody to answer and nothing to
    /// log.
    pub(crate) nothing_was_sent: bool,
}

impl ReadRefusal {
    const fn new(reason: Reason) -> Self {
        Self {
            error: ApiError::refused(reason),
            verb: None,
            nothing_was_sent: false,
        }
    }
}

/// Reads one request from `stream`, or says why not.
///
/// `accepted` is when the connection was accepted: the header deadline counts from there, so a
/// connection that waited for a thread does not get the time again. Once it has passed, what the
/// client had sent by then is still read, without waiting: a request that arrived whole is not
/// refused because this server came to it late (D-F12-140).
pub(crate) fn read_request(
    stream: &mut dyn crate::http::Conn,
    limits: &Limits,
    accepted: Instant,
    planes: Planes,
) -> Result<Request, ReadRefusal> {
    let read = read_head(stream, limits, accepted, planes);
    // The look past the deadline reads without waiting; what follows the head waits as before.
    if stream.set_nonblocking(false).is_err() {
        return Err(ReadRefusal::new(Reason::MalformedRequest));
    }
    read
}

fn read_head(
    stream: &mut dyn crate::http::Conn,
    limits: &Limits,
    accepted: Instant,
    planes: Planes,
) -> Result<Request, ReadRefusal> {
    let mut buffer = vec![0_u8; limits.max_header_bytes];
    let mut filled = 0;
    let deadline = accepted + limits.header_deadline;
    // Past the deadline the socket is read once, for what is there: bytes that arrive after that
    // look were sent after the deadline, and a client sending fast does not keep it reading.
    let mut looked = false;

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let late = remaining.is_zero();
        if late && looked {
            return Err(ReadRefusal::new(Reason::RequestTimeout));
        }
        let set = if late {
            // Past the deadline: only what is already here, which the buffer bounds.
            stream.set_nonblocking(true)
        } else {
            // A zero timeout would mean "wait for ever" to the socket, hence the floor.
            stream.set_read_timeout(Some(remaining.max(Duration::from_millis(1))))
        };
        if set.is_err() {
            return Err(ReadRefusal::new(Reason::MalformedRequest));
        }
        let read = match stream.read(&mut buffer[filled..]) {
            Ok(0) => {
                return Err(ReadRefusal {
                    nothing_was_sent: filled == 0,
                    ..ReadRefusal::new(Reason::MalformedRequest)
                });
            }
            Ok(read) => {
                looked = late;
                read
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if late {
                    return Err(ReadRefusal::new(Reason::RequestTimeout));
                }
                // The deadline has come while waiting: one look at what arrived meanwhile.
                continue;
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(ReadRefusal::new(Reason::MalformedRequest)),
        };
        let fresh = filled..filled + read;
        filled += read;

        // A header block ends with a line feed, so a read without one cannot have completed it.
        // This keeps a client that sends one byte at a time from buying a parse of the whole
        // buffer with each of them.
        if buffer[fresh].contains(&b'\n')
            && let Some((mut request, head)) = parse(&buffer[..filled], limits, planes)?
        {
            // What came after the header block is the beginning of a body. It is kept, not
            // read: nothing looks at it until the request has passed every check before it.
            request.body_start = buffer[head..filled].to_vec();
            return Ok(request);
        }
        if filled == buffer.len() {
            return Err(ReadRefusal::new(Reason::HeadersTooLarge));
        }
    }
}

/// What a server serves besides its readers, which decides how check 3 judges a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Planes {
    /// The model endpoint is mounted: a path under `/v1` is the data plane's (D-F12-32).
    pub(crate) data: bool,
    /// A `Host` is mounted: the control plane has writing routes (D-F12-57).
    pub(crate) writers: bool,
}

impl Planes {
    /// The most body any route of the control plane takes (D-F12-56): none without a writer.
    const fn ceiling(self, limits: &Limits) -> u64 {
        if self.writers {
            limits.max_command_bytes
        } else {
            limits.max_body_bytes
        }
    }
}

/// Parses what has arrived. `Ok(None)` means the header block is not complete yet; otherwise
/// the request and the length of its header block.
fn parse(
    bytes: &[u8],
    limits: &Limits,
    planes: Planes,
) -> Result<Option<(Request, usize)>, ReadRefusal> {
    let mut headers = vec![httparse::EMPTY_HEADER; limits.max_headers];
    let mut parsed = httparse::Request::new(&mut headers);
    let head = match parsed.parse(bytes) {
        Ok(httparse::Status::Partial) => return Ok(None),
        Ok(httparse::Status::Complete(head)) => head,
        Err(httparse::Error::TooManyHeaders) => {
            return Err(ReadRefusal::new(Reason::HeadersTooLarge));
        }
        Err(httparse::Error::Version) => {
            return Err(ReadRefusal::new(Reason::VersionNotSupported));
        }
        Err(_) => return Err(ReadRefusal::new(Reason::MalformedRequest)),
    };

    let verb = Verb::parse(parsed.method.unwrap_or_default());
    let refuse = |reason| ReadRefusal {
        verb: Some(verb),
        ..ReadRefusal::new(reason)
    };

    // Origin form only: a path that starts with a slash. An absolute URL in the request line
    // would let the line and the `Host` header name two different hosts.
    let target = parsed.path.unwrap_or_default();
    if !target.starts_with('/') {
        return Err(refuse(Reason::MalformedRequest));
    }
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_owned(), Some(query.to_owned())),
        None => (target.to_owned(), None),
    };

    let mut request = Request {
        verb,
        path,
        query,
        host: Vec::new(),
        origin: Vec::new(),
        fetch_site: Vec::new(),
        authorization: Vec::new(),
        content_length: None,
        content_type: None,
        media_types: Vec::new(),
        idempotency_keys: Vec::new(),
        challenges: Vec::new(),
        accept: None,
        websocket: WebSocketOpening::default(),
        body_start: Vec::new(),
    };
    // Which plane the path is on decides one thing here: whether a declared body is refused
    // from the headers, as it is on the control plane, or left for the route to judge after
    // the token, as on the data plane (D-F12-34).
    // A server with no data plane mounted has one plane, and every path is on it.
    let data_plane = planes.data && is_data_plane(&request.path);
    let ceiling = planes.ceiling(limits);
    let mut declared_body = false;
    // The two headers that cross to an engine. One that is not text is not passed on.
    let text = |value: &[u8]| {
        std::str::from_utf8(value)
            .ok()
            .map(|text| text.trim().to_owned())
    };

    for header in &*parsed.headers {
        let name = header.name;
        let kept = if name.eq_ignore_ascii_case("host") {
            Some(&mut request.host)
        } else if name.eq_ignore_ascii_case("origin") {
            Some(&mut request.origin)
        } else if name.eq_ignore_ascii_case("sec-fetch-site") {
            Some(&mut request.fetch_site)
        } else if name.eq_ignore_ascii_case("authorization") {
            Some(&mut request.authorization)
        } else if !data_plane && name.eq_ignore_ascii_case("content-type") {
            Some(&mut request.media_types)
        } else if !data_plane && name.eq_ignore_ascii_case("idempotency-key") {
            Some(&mut request.idempotency_keys)
        } else if !data_plane && name.eq_ignore_ascii_case(crate::identity::CHALLENGE_HEADER) {
            Some(&mut request.challenges)
        } else {
            None
        };
        if let Some(values) = kept {
            // A header the checks read must be text; one that is not is no header of ours.
            let value =
                std::str::from_utf8(header.value).map_err(|_| refuse(Reason::MalformedRequest))?;
            values.push(value.trim().to_owned());
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            declared_body = true;
        } else if name.eq_ignore_ascii_case("content-length") {
            let length = std::str::from_utf8(header.value)
                .ok()
                .and_then(|text| text.trim().parse::<u64>().ok())
                .ok_or_else(|| refuse(Reason::MalformedRequest))?;
            // Two lengths that differ are two requests in one: neither is believed.
            if request
                .content_length
                .is_some_and(|stated| stated != length)
            {
                return Err(refuse(Reason::MalformedRequest));
            }
            request.content_length = Some(length);
            if length > ceiling && !data_plane {
                declared_body = true;
            }
        } else if data_plane {
            request.read_data_header(name, text(header.value));
        }
    }
    if declared_body {
        return Err(refuse(Reason::BodyTooLarge));
    }
    Ok(Some((request, head)))
}

/// The parser alone, for the fuzz harness (spec F20, D-F20-37): the default limits and both
/// planes, whatever it answers.
#[cfg(feature = "fuzz")]
pub(crate) fn parse_for_fuzz(bytes: &[u8]) {
    let _ = parse(
        bytes,
        &Limits::default(),
        Planes {
            data: true,
            writers: true,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;
    use std::net::TcpStream;

    fn parsed(text: &str) -> Result<Option<Request>, ReadRefusal> {
        parse(text.as_bytes(), &Limits::default(), Planes::default())
            .map(|read| read.map(|(request, _)| request))
    }

    /// The same request as a server with the data plane mounted reads it.
    fn mounted(text: &str) -> Result<Option<Request>, ReadRefusal> {
        let planes = Planes {
            data: true,
            writers: false,
        };
        parse(text.as_bytes(), &Limits::default(), planes)
            .map(|read| read.map(|(request, _)| request))
    }

    /// The same request as a server with a `Host` mounted reads it (D-F12-56).
    fn writing(text: &str) -> Result<Option<Request>, ReadRefusal> {
        let planes = Planes {
            data: false,
            writers: true,
        };
        parse(text.as_bytes(), &Limits::default(), planes)
            .map(|read| read.map(|(request, _)| request))
    }

    /// Check 3 with a `Host`: a body up to `max_command_bytes` goes on to the token; one byte
    /// more, or a body of no stated length, is refused from the headers. Without one, any body is
    /// refused, as in M4.
    #[test]
    fn check_three_judges_a_body_by_the_most_a_writing_route_takes() {
        let head =
            |extra: &str| format!("POST /fire/v1/kb/sync HTTP/1.1\r\nHost: x\r\n{extra}\r\n");
        let most = Limits::default().max_command_bytes;
        let fits = writing(&head(&format!("Content-Length: {most}\r\n")))
            .unwrap()
            .unwrap();
        assert_eq!(fits.content_length, Some(most));
        for refused in [
            format!("Content-Length: {}\r\n", most + 1),
            "Transfer-Encoding: chunked\r\n".to_owned(),
        ] {
            let refusal = writing(&head(&refused)).unwrap_err();
            assert_eq!(refusal.error.reason(), Some("BODY_TOO_LARGE"), "{refused}");
        }
        let one = parsed(&head("Content-Length: 1\r\n")).unwrap_err();
        assert_eq!(one.error.reason(), Some("BODY_TOO_LARGE"));
    }

    /// The two headers a writing route reads are kept as every value sent, so the route — not
    /// the reader — decides what two of them mean.
    #[test]
    fn the_media_type_and_the_idempotency_key_are_kept_on_the_control_plane() {
        let request = writing(
            "POST /fire/v1/runs HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n\
             Idempotency-Key: abcdefghijklmnop\r\nidempotency-key: second-one-here-x\r\n\r\n",
        )
        .unwrap()
        .unwrap();
        assert_eq!(request.media_types, ["application/json"]);
        assert_eq!(
            request.idempotency_keys,
            ["abcdefghijklmnop", "second-one-here-x"]
        );
    }

    #[test]
    fn a_declared_body_is_left_for_the_route_on_the_data_plane_only() {
        let post = |path: &str| {
            format!(
                "POST {path} HTTP/1.1
Host: x
Content-Length: 12
Content-Type: application/json
Accept: text/event-stream

"
            )
        };
        // On the data plane the length is kept and nothing is refused yet.
        let request = mounted(&post("/v1/chat/completions")).unwrap().unwrap();
        assert_eq!(request.content_length, Some(12));
        assert_eq!(request.content_type.as_deref(), Some("application/json"));
        assert_eq!(request.accept.as_deref(), Some("text/event-stream"));
        // On the control plane, and on a server with no data plane at all, it is refused from
        // the headers as it always was.
        for refused in [
            mounted(&post("/fire/v1/status")),
            parsed(&post("/v1/chat/completions")),
        ] {
            assert_eq!(refused.unwrap_err().error.reason(), Some("BODY_TOO_LARGE"));
        }
        // A path that only begins like the data plane's is not on it.
        assert!(mounted(&post("/v10/x")).is_err());
        assert!(is_data_plane("/v1") && is_data_plane("/v1/models") && !is_data_plane("/v1x"));
        // A `Transfer-Encoding` stays refused on both planes.
        let chunked = "POST /v1/chat/completions HTTP/1.1
Host: x
Transfer-Encoding: chunked

";
        assert_eq!(
            mounted(chunked).unwrap_err().error.reason(),
            Some("BODY_TOO_LARGE")
        );
        // Two lengths that differ are refused; the same one twice is one length.
        let two = "POST /v1/completions HTTP/1.1
Host: x
Content-Length: 3
Content-Length: 4

";
        assert_eq!(
            mounted(two).unwrap_err().error.reason(),
            Some("MALFORMED_REQUEST")
        );
        let same = "POST /v1/completions HTTP/1.1
Host: x
Content-Length: 3
Content-Length: 3

";
        assert_eq!(mounted(same).unwrap().unwrap().content_length, Some(3));
    }

    fn reason(text: &str) -> Option<&'static str> {
        parsed(text)
            .err()
            .and_then(|refusal| refusal.error.reason())
    }

    #[test]
    fn a_request_is_split_into_what_the_checks_read() {
        let request = parsed(
            "GET /fire/v1/status?x=1 HTTP/1.1\r\nHost: 127.0.0.1:3473\r\nORIGIN: http://a\r\n\
             Authorization:  Bearer abc \r\nAccept: */*\r\n\r\n",
        )
        .unwrap()
        .unwrap();
        assert_eq!(request.verb, Verb::Get);
        assert_eq!(request.path, "/fire/v1/status");
        assert_eq!(request.query.as_deref(), Some("x=1"));
        assert_eq!(request.host, ["127.0.0.1:3473"]);
        assert_eq!(request.origin, ["http://a"]);
        assert_eq!(request.authorization, ["Bearer abc"]);
        assert_eq!(request.fetch_site, Vec::<String>::new());
    }

    #[test]
    fn an_unfinished_header_block_is_not_a_request_yet() {
        assert!(parsed("GET / HTTP/1.1\r\nHost: x\r\n").unwrap().is_none());
        assert!(parsed("GET / HT").unwrap().is_none());
    }

    #[test]
    fn every_value_of_a_repeated_header_is_kept_for_the_check() {
        let request = parsed("GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n")
            .unwrap()
            .unwrap();
        assert_eq!(request.host, ["a", "b"]);
    }

    #[test]
    fn a_declared_body_is_refused_from_the_headers() {
        assert_eq!(
            reason("POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\n\r\n"),
            Some("BODY_TOO_LARGE")
        );
        assert_eq!(
            reason("POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n"),
            Some("BODY_TOO_LARGE")
        );
        // An empty body is no body: a bodiless POST from a browser says exactly this.
        assert!(
            parsed("POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n")
                .unwrap()
                .is_some()
        );
        assert_eq!(
            reason("POST / HTTP/1.1\r\nHost: x\r\nContent-Length: many\r\n\r\n"),
            Some("MALFORMED_REQUEST")
        );
    }

    #[test]
    fn only_a_path_is_a_request_target() {
        assert_eq!(
            reason("GET http://attacker.example/fire/v1/status HTTP/1.1\r\nHost: x\r\n\r\n"),
            Some("MALFORMED_REQUEST")
        );
        assert_eq!(
            reason("OPTIONS * HTTP/1.1\r\nHost: x\r\n\r\n"),
            Some("MALFORMED_REQUEST")
        );
    }

    #[test]
    fn another_protocol_version_and_a_broken_line_have_their_own_reasons() {
        assert_eq!(
            reason("GET / HTTP/2.0\r\nHost: x\r\n\r\n"),
            Some("VERSION_NOT_SUPPORTED")
        );
        assert_eq!(
            reason("GET / HTTP/1.1\r\nHo st: x\r\n\r\n"),
            Some("MALFORMED_REQUEST")
        );
    }

    #[test]
    fn one_header_line_too_many_is_refused() {
        let limits = Limits::default();
        let mut text = String::from("GET / HTTP/1.1\r\n");
        for index in 0..=limits.max_headers {
            let _ = write!(text, "X-{index}: v\r\n");
        }
        text.push_str("\r\n");
        let refusal = parse(text.as_bytes(), &limits, Planes::default()).unwrap_err();
        assert_eq!(refusal.error.reason(), Some("HEADERS_TOO_LARGE"));
    }

    /// A connection from the loopback address: the client's end and the server's, with `sent`
    /// already arrived at the server's end.
    fn arrived(sent: &[u8]) -> (TcpStream, TcpStream) {
        use std::io::Write as _;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        client.write_all(sent).unwrap();
        // The event: every byte is in the server's socket, where a look without waiting finds it.
        let mut seen = vec![0_u8; sent.len()];
        while server.peek(&mut seen).unwrap() < sent.len() {}
        (client, server)
    }

    /// When the connection was accepted, for a thread that came to it after its deadline.
    fn long_ago(limits: &Limits) -> Instant {
        Instant::now()
            .checked_sub(limits.header_deadline + Duration::from_secs(1))
            .unwrap()
    }

    #[test]
    fn a_request_that_arrived_whole_is_served_when_it_is_read_after_its_deadline() {
        let limits = Limits::default();
        let (_client, mut server) =
            arrived(b"GET /fire/v1/status HTTP/1.1\r\nHost: 127.0.0.1:3473\r\n\r\n");
        let request = read_request(&mut server, &limits, long_ago(&limits), Planes::default())
            .unwrap_or_else(|refusal| panic!("refused: {:?}", refusal.error.reason()));
        assert_eq!(request.path, "/fire/v1/status");
        assert_eq!(request.host, ["127.0.0.1:3473"]);
    }

    /// One look past the deadline, and no more: a client that is still sending when the server
    /// comes to it late is not read for as long as it sends, nor up to the buffer's end.
    #[test]
    fn a_client_still_sending_past_the_deadline_is_looked_at_once() {
        use std::io::Write as _;
        let limits = Limits::default();
        let (mut client, mut server) = arrived(b"GET /fire/v1/status HTTP/1.1\r\n");
        let sending = std::thread::spawn(move || {
            // Header lines without end, as fast as the socket takes them, until it is closed.
            while client.write_all(b"X-More: more\r\n").is_ok() {}
        });
        let refusal = read_request(&mut server, &limits, long_ago(&limits), Planes::default())
            .map(|request| request.path)
            .unwrap_err();
        assert_eq!(refusal.error.reason(), Some("REQUEST_TIMEOUT"));
        drop(server);
        sending.join().unwrap();
    }

    #[test]
    fn half_a_request_read_after_its_deadline_is_late() {
        let limits = Limits::default();
        let (_client, mut server) = arrived(b"GET /fire/v1/sta");
        let refusal = read_request(&mut server, &limits, long_ago(&limits), Planes::default())
            .map(|request| request.path)
            .unwrap_err();
        assert_eq!(refusal.error.reason(), Some("REQUEST_TIMEOUT"));
    }

    #[test]
    fn the_method_in_a_log_line_is_never_the_clients_own_word() {
        assert_eq!(Verb::parse("GET").as_str(), "GET");
        assert_eq!(Verb::parse("fire_adm_secret").as_str(), "-");
        assert_eq!(Verb::parse("get").as_str(), "-");
    }
}
