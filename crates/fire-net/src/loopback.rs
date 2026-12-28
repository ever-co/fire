// SPDX-License-Identifier: Apache-2.0
//! The loopback client (spec F03, `AR-F03-4`; spec F10, D-F10-15; spec F11, D-F11-17): one
//! request to a program on this machine that Fire itself started.
//!
//! It can reach `127.0.0.1` and a port, and nothing else — or, through [`ask_at`], another
//! address of the loopback range a person named, which a [`LoopbackHost`] can only hold. There
//! is no host name to write, so there is no name to resolve; no proxy is read from anywhere; a redirect is returned as the answer
//! it is and never followed; and every wait has an end. It speaks plain HTTP/1.1 over the
//! standard library's socket, with no TLS stack behind it, which is why it is built with the
//! crate's `https` feature off as well as on.
//!
//! There are two ways to use it. [`ask`] reads a whole, bounded answer: a probe. [`begin`]
//! gives an [`Exchange`] whose answer is read as it arrives — its head when it is there, then
//! its body piece by piece — by a caller that has something else to look at between two
//! pieces: a client that may have gone away. Dropping an exchange closes the connection,
//! which is what tells the program that nobody is listening any more.

use std::fmt::Write as _;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The request's method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopbackMethod {
    /// `GET`.
    Get,
    /// `HEAD`: the answer has no body.
    Head,
    /// `POST`.
    Post,
    /// `DELETE`: what a benchmark asks of a job it made, once it has read it (spec F06,
    /// D-F06-86).
    Delete,
}

impl LoopbackMethod {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Delete => "DELETE",
        }
    }
}

/// One request to a port of the loopback address.
#[derive(Debug, Clone, Copy)]
pub struct LoopbackRequest<'a> {
    /// The method.
    pub method: LoopbackMethod,
    /// The path and query, starting with `/`.
    pub path: &'a str,
    /// A credential to present as a bearer in the authorisation header. `None`: none is sent.
    pub bearer: Option<&'a str>,
    /// The body's media type. `None`: none is stated.
    pub content_type: Option<&'a str>,
    /// The media types the caller accepts. `None`: any.
    pub accept: Option<&'a str>,
    /// The body. Empty: the request has none.
    pub body: &'a [u8],
}

/// The bounds of one whole request made with [`ask`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopbackLimits {
    /// How long the connection may take to open.
    pub connect: Duration,
    /// How long the whole exchange may take, the connection included.
    pub total: Duration,
    /// The most of an answer's body that is read, in bytes. A longer one is an error, not a
    /// cut answer.
    pub body_bytes: usize,
}

/// A whole answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopbackResponse {
    /// The status, as the program gave it. A redirect is returned, never followed.
    pub status: u16,
    /// The body, whole.
    pub body: Vec<u8>,
}

/// The head of an answer: what the program said before its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerHead {
    /// The status, as the program gave it. A redirect is returned, never followed.
    pub status: u16,
    /// The body's media type, as the program stated it. `None`: it stated none.
    pub content_type: Option<String>,
    /// The body's length, as the program stated it. `None`: it stated none — the body comes
    /// in chunks, or ends when the program closes.
    pub content_length: Option<u64>,
}

/// One reading of an answer's body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyRead {
    /// This many bytes were put into the buffer.
    Bytes(usize),
    /// Nothing came in the time given. The body has not ended.
    NotYet,
    /// The body is whole: the length the program stated was reached, its last chunk came, or
    /// — where it stated neither — it closed.
    End,
}

/// Why there is no answer.
#[derive(Debug, thiserror::Error)]
pub enum LoopbackError {
    /// The path does not start with `/`, or holds a space or a control character; or a
    /// header's value holds a control character.
    #[error("the path of a loopback request is not a path")]
    Path,
    /// Nothing is listening on the port. For a program that is still starting, this is "not
    /// yet". Windows tries a closed port again for about two seconds before it says so: with
    /// less time than that to connect, a closed port shows as [`LoopbackError::TimedOut`],
    /// which a caller that waits for a program reads the same way.
    #[error("nothing is listening on the port")]
    Refused,
    /// The exchange did not finish in its time.
    #[error("the request did not finish in its time")]
    TimedOut,
    /// What came back is not an HTTP answer.
    #[error("the answer is not an HTTP answer")]
    NotHttp,
    /// The answer's body is longer than may be read.
    #[error("the answer is longer than may be read")]
    TooLarge,
    /// The program closed the connection before its answer was whole: before its head, or
    /// short of the length or the last chunk it had promised.
    #[error("the program closed before its answer was whole")]
    Closed,
    /// The caller's cancel flag was set while the asking waited ([`ask_unless`]).
    #[error("the asking was cancelled")]
    Cancelled,
    /// The connection failed in another way.
    #[error("the connection failed")]
    Io(#[source] io::Error),
}

/// How long an asking that can be cancelled waits between two looks at its flag.
pub const CANCEL_POLL: Duration = Duration::from_millis(100);

/// The most of an answer's head that is read.
const HEAD_BYTES: usize = 64 << 10;

fn failed(error: io::Error) -> LoopbackError {
    match error.kind() {
        io::ErrorKind::ConnectionRefused => LoopbackError::Refused,
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => LoopbackError::TimedOut,
        io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::BrokenPipe
        | io::ErrorKind::UnexpectedEof => LoopbackError::Closed,
        _ => LoopbackError::Io(error),
    }
}

/// How a body's end is known.
#[derive(Debug)]
enum Framing {
    /// The head is not here yet.
    Unknown,
    /// This many bytes are still to come.
    Length(u64),
    /// Chunks, each announced by its size.
    Chunked(Chunk),
    /// Until the program closes.
    UntilClose,
    /// The body is whole.
    Done,
}

/// Where in a body that comes in chunks the reading is.
#[derive(Debug)]
enum Chunk {
    /// At the line that states the next chunk's size.
    Size,
    /// Inside a chunk, with this many bytes of it to come.
    Data(u64),
    /// At the line end that follows a chunk's data.
    DataEnd,
    /// After the last chunk, at the lines that may follow it.
    Trailer,
}

/// A request that was sent, and its answer as far as it has arrived.
#[derive(Debug)]
pub struct Exchange {
    stream: TcpStream,
    method: LoopbackMethod,
    /// What has arrived and has not been handed on.
    raw: Vec<u8>,
    framing: Framing,
    closed: bool,
}

/// Connects to `127.0.0.1` on `port` and sends `request`. The connection may take `connect`
/// to open, and the request `send` to be written.
pub fn begin(
    port: u16,
    request: &LoopbackRequest<'_>,
    connect: Duration,
    send: Duration,
) -> Result<Exchange, LoopbackError> {
    begin_with(
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        request,
        &[],
        (connect, send),
    )
}

/// An address of the loopback range (`127.0.0.0/8`, `::1`): the only kind of host this client
/// may be given. Another host cannot be made into one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopbackHost(std::net::IpAddr);

impl LoopbackHost {
    /// `address`, when it is a loopback address; `None` for any other.
    #[must_use]
    pub fn new(address: std::net::IpAddr) -> Option<Self> {
        address.is_loopback().then_some(Self(address))
    }
}

/// [`begin`], with `headers` sent beside the usual ones: each a name of letters, digits and `-`,
/// and a value with no control character (an `Idempotency-Key`, spec F12, D-F12-61).
fn begin_with(
    address: SocketAddr,
    request: &LoopbackRequest<'_>,
    headers: &[(&str, &str)],
    (connect, send): (Duration, Duration),
) -> Result<Exchange, LoopbackError> {
    let has_control = |text: &str| text.chars().any(char::is_control);
    let named = |name: &str| {
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    if !request.path.starts_with('/')
        || request
            .path
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
        || request.bearer.is_some_and(has_control)
        || request.content_type.is_some_and(has_control)
        || request.accept.is_some_and(has_control)
        || headers
            .iter()
            .any(|(name, value)| !named(name) || has_control(value))
    {
        return Err(LoopbackError::Path);
    }

    let mut stream = TcpStream::connect_timeout(&address, connect).map_err(failed)?;
    let mut head = format!(
        "{} {} HTTP/1.1\r\nhost: {address}\r\nconnection: close\r\naccept: {}\r\n",
        request.method.as_str(),
        request.path,
        request.accept.unwrap_or("*/*")
    );
    if let Some(bearer) = request.bearer {
        let _ = write!(head, "authorization: Bearer {bearer}\r\n");
    }
    if let Some(kind) = request.content_type {
        let _ = write!(head, "content-type: {kind}\r\n");
    }
    for (name, value) in headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    if !request.body.is_empty() || request.method == LoopbackMethod::Post {
        let _ = write!(head, "content-length: {}\r\n", request.body.len());
    }
    head.push_str("\r\n");
    stream
        .set_write_timeout(Some(send.max(Duration::from_millis(1))))
        .map_err(failed)?;
    stream.write_all(head.as_bytes()).map_err(failed)?;
    stream.write_all(request.body).map_err(failed)?;
    stream.flush().map_err(failed)?;
    Ok(Exchange {
        stream,
        method: request.method,
        raw: Vec::new(),
        framing: Framing::Unknown,
        closed: false,
    })
}

impl Exchange {
    /// Reads from the socket for at most `wait`. `Ok(false)`: nothing came in that time.
    fn fill(&mut self, wait: Duration) -> Result<bool, LoopbackError> {
        if self.closed {
            return Ok(true);
        }
        self.stream
            .set_read_timeout(Some(wait.max(Duration::from_millis(1))))
            .map_err(failed)?;
        let mut buffer = [0_u8; 16 << 10];
        match self.stream.read(&mut buffer) {
            Ok(0) => {
                self.closed = true;
                Ok(true)
            }
            Ok(read) => {
                self.raw.extend_from_slice(&buffer[..read]);
                Ok(true)
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                Ok(false)
            }
            // A program that closes hard has closed.
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                ) =>
            {
                self.closed = true;
                Ok(true)
            }
            Err(error) => Err(failed(error)),
        }
    }

    /// Waits at most `wait` for the answer's head. `Ok(None)`: it is not here yet, and the
    /// call may be made again.
    pub fn head(&mut self, wait: Duration) -> Result<Option<AnswerHead>, LoopbackError> {
        let deadline = Instant::now() + wait;
        loop {
            if let Some(end) = self.raw.windows(4).position(|window| window == b"\r\n\r\n") {
                let head = parse_head(&self.raw[..end]).ok_or(LoopbackError::NotHttp)?;
                self.raw.drain(..end + 4);
                self.framing = if self.method == LoopbackMethod::Head {
                    Framing::Done
                } else if head.1 {
                    Framing::Chunked(Chunk::Size)
                } else {
                    match head.0.content_length {
                        Some(0) => Framing::Done,
                        Some(length) => Framing::Length(length),
                        None => Framing::UntilClose,
                    }
                };
                return Ok(Some(head.0));
            }
            if self.raw.len() > HEAD_BYTES {
                return Err(LoopbackError::NotHttp);
            }
            if self.closed {
                // Closed with nothing, or with something that never became a head.
                return Err(if self.raw.is_empty() {
                    LoopbackError::Closed
                } else {
                    LoopbackError::NotHttp
                });
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || !self.fill(left)? {
                return Ok(None);
            }
        }
    }

    /// Reads the next piece of the body into `buffer`, waiting at most `wait` for it. The
    /// bytes are the body's own: where the program sent chunks, their framing is taken off.
    /// To be called once [`Exchange::head`] has given the head.
    pub fn read(&mut self, buffer: &mut [u8], wait: Duration) -> Result<BodyRead, LoopbackError> {
        if buffer.is_empty() {
            return Ok(BodyRead::Bytes(0));
        }
        let deadline = Instant::now() + wait;
        loop {
            if let Some(read) = self.take(buffer)? {
                return Ok(read);
            }
            if self.closed {
                return match self.framing {
                    Framing::UntilClose | Framing::Done => {
                        self.framing = Framing::Done;
                        Ok(BodyRead::End)
                    }
                    // Short of what was promised.
                    _ => Err(LoopbackError::Closed),
                };
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || !self.fill(left)? {
                return Ok(BodyRead::NotYet);
            }
        }
    }

    /// Hands on what has arrived of the body, if anything of it has. `Ok(None)`: more must
    /// arrive first.
    fn take(&mut self, buffer: &mut [u8]) -> Result<Option<BodyRead>, LoopbackError> {
        loop {
            match &mut self.framing {
                Framing::Unknown => return Err(LoopbackError::NotHttp),
                Framing::Done => return Ok(Some(BodyRead::End)),
                Framing::UntilClose => {
                    if self.raw.is_empty() {
                        return Ok(None);
                    }
                    return Ok(Some(self.hand_on(buffer, u64::MAX)));
                }
                Framing::Length(left) => {
                    let left = *left;
                    if self.raw.is_empty() {
                        return Ok(None);
                    }
                    let BodyRead::Bytes(handed) = self.hand_on(buffer, left) else {
                        return Ok(None);
                    };
                    let left = left - handed as u64;
                    self.framing = if left == 0 {
                        Framing::Done
                    } else {
                        Framing::Length(left)
                    };
                    return Ok(Some(BodyRead::Bytes(handed)));
                }
                Framing::Chunked(Chunk::Size) => {
                    let Some(line) = self.line()? else {
                        return Ok(None);
                    };
                    let size = line.split(';').next().unwrap_or_default().trim();
                    let size = u64::from_str_radix(size, 16).map_err(|_| LoopbackError::NotHttp)?;
                    self.framing = Framing::Chunked(if size == 0 {
                        Chunk::Trailer
                    } else {
                        Chunk::Data(size)
                    });
                }
                Framing::Chunked(Chunk::Data(left)) => {
                    let left = *left;
                    if self.raw.is_empty() {
                        return Ok(None);
                    }
                    let BodyRead::Bytes(handed) = self.hand_on(buffer, left) else {
                        return Ok(None);
                    };
                    let left = left - handed as u64;
                    self.framing = Framing::Chunked(if left == 0 {
                        Chunk::DataEnd
                    } else {
                        Chunk::Data(left)
                    });
                    return Ok(Some(BodyRead::Bytes(handed)));
                }
                Framing::Chunked(Chunk::DataEnd) => {
                    if self.raw.len() < 2 {
                        return Ok(None);
                    }
                    if &self.raw[..2] != b"\r\n" {
                        return Err(LoopbackError::NotHttp);
                    }
                    self.raw.drain(..2);
                    self.framing = Framing::Chunked(Chunk::Size);
                }
                Framing::Chunked(Chunk::Trailer) => {
                    let Some(line) = self.line()? else {
                        return Ok(None);
                    };
                    if line.is_empty() {
                        self.framing = Framing::Done;
                    }
                }
            }
        }
    }

    /// Moves at most `most` bytes of what has arrived into `buffer`.
    fn hand_on(&mut self, buffer: &mut [u8], most: u64) -> BodyRead {
        let most = usize::try_from(most).unwrap_or(usize::MAX);
        let count = self.raw.len().min(buffer.len()).min(most);
        buffer[..count].copy_from_slice(&self.raw[..count]);
        self.raw.drain(..count);
        BodyRead::Bytes(count)
    }

    /// One line of the chunk framing, without its end. `Ok(None)`: it has not all arrived.
    fn line(&mut self) -> Result<Option<String>, LoopbackError> {
        let Some(end) = self.raw.windows(2).position(|window| window == b"\r\n") else {
            // A size line is a few characters; one that goes on is not chunk framing.
            return if self.raw.len() > 1024 {
                Err(LoopbackError::NotHttp)
            } else {
                Ok(None)
            };
        };
        let line = std::str::from_utf8(&self.raw[..end])
            .map_err(|_| LoopbackError::NotHttp)?
            .to_owned();
        self.raw.drain(..end + 2);
        Ok(Some(line))
    }
}

/// The head's members, and whether the body comes in chunks.
fn parse_head(head: &[u8]) -> Option<(AnswerHead, bool)> {
    let text = std::str::from_utf8(head).ok()?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split(' ');
    if !first.next()?.starts_with("HTTP/1.") {
        return None;
    }
    let mut answer = AnswerHead {
        status: first.next()?.parse().ok()?,
        content_type: None,
        content_length: None,
    };
    let mut chunked = false;
    for line in lines {
        let (name, value) = line.split_once(':')?;
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            answer.content_length = Some(value.parse().ok()?);
        } else if name.eq_ignore_ascii_case("content-type") {
            answer.content_type = Some(value.to_owned());
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            chunked = value.to_ascii_lowercase().contains("chunked");
        }
    }
    Some((answer, chunked))
}

/// Makes one request to `127.0.0.1` on `port` and reads its whole answer.
pub fn ask(
    port: u16,
    request: &LoopbackRequest<'_>,
    limits: &LoopbackLimits,
) -> Result<LoopbackResponse, LoopbackError> {
    ask_while(localhost(port), (request, &[]), limits, None)
}

/// [`ask`], of `host` instead of `127.0.0.1`: a loopback address an override variable names for
/// a program Fire did not start (spec F02, D-F02-73), so that its answer is that host's.
pub fn ask_at(
    host: LoopbackHost,
    port: u16,
    request: &LoopbackRequest<'_>,
    limits: &LoopbackLimits,
) -> Result<LoopbackResponse, LoopbackError> {
    ask_while(SocketAddr::new(host.0, port), (request, &[]), limits, None)
}

/// `127.0.0.1` on `port`.
fn localhost(port: u16) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, port))
}

/// [`ask`], with `headers` sent beside the usual ones: each a name of letters, digits and `-`,
/// and a value with no control character. It is how a command sends the local API the
/// `Idempotency-Key` a request that creates something needs (spec F12, D-F12-61).
pub fn ask_with(
    port: u16,
    request: &LoopbackRequest<'_>,
    headers: &[(&str, &str)],
    limits: &LoopbackLimits,
) -> Result<LoopbackResponse, LoopbackError> {
    ask_while(localhost(port), (request, headers), limits, None)
}

/// [`ask`], given up as soon as `cancel` is set: the flag is looked at before the connection
/// is opened and at least every [`CANCEL_POLL`] while the answer is waited for, and a set
/// flag is [`LoopbackError::Cancelled`] — not a timeout, and not an answer. The connection
/// is closed by being dropped, as a timeout closes it.
///
/// [`begin`], [`Exchange::head`] and [`Exchange::read`] need no such form: each takes the
/// wait of one call, and a caller that has a flag looks at it between two calls.
pub fn ask_unless(
    port: u16,
    request: &LoopbackRequest<'_>,
    limits: &LoopbackLimits,
    cancel: &AtomicBool,
) -> Result<LoopbackResponse, LoopbackError> {
    ask_while(localhost(port), (request, &[]), limits, Some(cancel))
}

fn ask_while(
    address: SocketAddr,
    (request, headers): (&LoopbackRequest<'_>, &[(&str, &str)]),
    limits: &LoopbackLimits,
    cancel: Option<&AtomicBool>,
) -> Result<LoopbackResponse, LoopbackError> {
    let deadline = Instant::now() + limits.total;
    let left = || {
        if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return Err(LoopbackError::Cancelled);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            Err(LoopbackError::TimedOut)
        } else if cancel.is_some() {
            Ok(left.min(CANCEL_POLL))
        } else {
            Ok(left)
        }
    };
    let mut exchange = begin_with(
        address,
        request,
        headers,
        (limits.connect.min(limits.total), left()?),
    )?;
    let head = loop {
        if let Some(head) = exchange.head(left()?)? {
            break head;
        }
    };
    if head
        .content_length
        .is_some_and(|length| length > limits.body_bytes as u64)
    {
        return Err(LoopbackError::TooLarge);
    }
    let mut body = Vec::new();
    let mut buffer = [0_u8; 8192];
    loop {
        match exchange.read(&mut buffer, left()?)? {
            BodyRead::Bytes(read) => {
                body.extend_from_slice(&buffer[..read]);
                if body.len() > limits.body_bytes {
                    return Err(LoopbackError::TooLarge);
                }
            }
            BodyRead::NotYet => {}
            BodyRead::End => break,
        }
    }
    Ok(LoopbackResponse {
        status: head.status,
        body,
    })
}

/// Asks `GET path` of `127.0.0.1` on `port` with one header besides the usual ones, and returns
/// the status and the value of one header of the answer — nothing of its body. It is how a
/// client asks the local API's `/health` to prove which state root it serves before sending it
/// a token (spec F12, D-F12-75): no credential goes with it.
pub fn ask_for_header(
    port: u16,
    path: &str,
    sent: (&str, &str),
    wanted: &str,
    limits: &LoopbackLimits,
) -> Result<(u16, Option<String>), LoopbackError> {
    let plain = |text: &str| !text.is_empty() && !text.chars().any(|c| c.is_control() || c == ':');
    if !path.starts_with('/')
        || path.chars().any(|c| c.is_whitespace() || c.is_control())
        || !plain(sent.0)
        || sent.1.chars().any(char::is_control)
    {
        return Err(LoopbackError::Path);
    }
    let deadline = Instant::now() + limits.total;
    let left = || {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            Err(LoopbackError::TimedOut)
        } else {
            Ok(left)
        }
    };
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream =
        TcpStream::connect_timeout(&address, limits.connect.min(limits.total)).map_err(failed)?;
    let head = format!(
        "GET {path} HTTP/1.1\r\nhost: {address}\r\nconnection: close\r\n{}: {}\r\n\r\n",
        sent.0, sent.1
    );
    stream.set_write_timeout(Some(left()?)).map_err(failed)?;
    stream.write_all(head.as_bytes()).map_err(failed)?;
    stream.flush().map_err(failed)?;
    let mut raw = Vec::new();
    let mut buffer = [0_u8; 4096];
    let end = loop {
        if let Some(end) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
            break end;
        }
        if raw.len() > HEAD_BYTES {
            return Err(LoopbackError::NotHttp);
        }
        stream.set_read_timeout(Some(left()?)).map_err(failed)?;
        match stream.read(&mut buffer) {
            Ok(0) => {
                return Err(if raw.is_empty() {
                    LoopbackError::Closed
                } else {
                    LoopbackError::NotHttp
                });
            }
            Ok(read) => raw.extend_from_slice(&buffer[..read]),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                return Err(LoopbackError::TimedOut);
            }
            Err(error) => return Err(failed(error)),
        }
    };
    let text = std::str::from_utf8(&raw[..end]).map_err(|_| LoopbackError::NotHttp)?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    if !first.next().unwrap_or_default().starts_with("HTTP/1.") {
        return Err(LoopbackError::NotHttp);
    }
    let status = first
        .next()
        .and_then(|code| code.parse().ok())
        .ok_or(LoopbackError::NotHttp)?;
    let mut found = None;
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(LoopbackError::NotHttp)?;
        if name.trim().eq_ignore_ascii_case(wanted) {
            // Two of the one header the caller wants: it is not told which to believe.
            if found.is_some() {
                return Ok((status, None));
            }
            found = Some(value.trim().to_owned());
        }
    }
    Ok((status, found))
}

// ── a WebSocket opening (spec F03, `AR-F03-M6-1`; spec F11, D-F11-48) ─────────

/// The GUID RFC 6455 §1.3 joins to a key to make its accept.
const WEBSOCKET_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// The `Sec-WebSocket-Accept` that answers `key` (RFC 6455 §4.2.2): the base 64 of the SHA-1
/// of the key and the GUID.
pub fn accept_key(key: &str) -> String {
    base64(&sha1(format!("{key}{WEBSOCKET_GUID}").as_bytes()))
}

/// A new `Sec-WebSocket-Key`: sixteen bytes `fill` makes, in base 64.
pub fn opening_key(fill: impl FnOnce(&mut [u8; 16])) -> String {
    let mut bytes = [0_u8; 16];
    fill(&mut bytes);
    base64(&bytes)
}

/// A connection opened as a WebSocket: what the program answered, and the connection, handed
/// over as the bytes that cross it each way.
#[derive(Debug)]
pub struct Upgraded {
    /// The status. `101` is an opening; any other is the program's refusal.
    pub status: u16,
    /// Every header of the answer, its name in lower case.
    pub headers: Vec<(String, String)>,
    /// The connection. Dropping it closes it.
    pub stream: Duplex,
}

impl Upgraded {
    /// The value of the header `name`, in lower case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(found, _)| found == name)
            .map(|(_, value)| value.as_str())
    }
}

/// What one reading of a [`Duplex`] gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuplexRead {
    /// This many bytes were put into the buffer.
    Bytes(usize),
    /// Nothing came in the time given.
    NotYet,
    /// The other end closed.
    Closed,
}

/// A connection after its opening: bytes each way, read with a wait, written whole.
#[derive(Debug)]
pub struct Duplex {
    stream: TcpStream,
    /// What arrived with the answer's head and has not been handed on.
    pending: Vec<u8>,
}

impl Duplex {
    /// Reads what has arrived, waiting at most `wait`.
    pub fn read(&mut self, buffer: &mut [u8], wait: Duration) -> Result<DuplexRead, LoopbackError> {
        if !self.pending.is_empty() {
            let count = self.pending.len().min(buffer.len());
            buffer[..count].copy_from_slice(&self.pending[..count]);
            self.pending.drain(..count);
            return Ok(DuplexRead::Bytes(count));
        }
        self.stream
            .set_read_timeout(Some(wait.max(Duration::from_millis(1))))
            .map_err(failed)?;
        match self.stream.read(buffer) {
            Ok(0) => Ok(DuplexRead::Closed),
            Ok(read) => Ok(DuplexRead::Bytes(read)),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                Ok(DuplexRead::NotYet)
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                ) =>
            {
                Ok(DuplexRead::Closed)
            }
            Err(error) => Err(failed(error)),
        }
    }

    /// Writes `bytes` whole, within `wait`.
    pub fn write(&mut self, bytes: &[u8], wait: Duration) -> Result<(), LoopbackError> {
        self.stream
            .set_write_timeout(Some(wait.max(Duration::from_millis(1))))
            .map_err(failed)?;
        self.stream.write_all(bytes).map_err(failed)?;
        self.stream.flush().map_err(failed)
    }
}

/// Opens a WebSocket to `127.0.0.1` on `port` at `path` (RFC 6455 §4.1): `GET` with the
/// upgrade, the key, version 13, the credential, and `headers` beside them — the
/// sub-protocols a client offered, never an extension. The answer's head is read within
/// `wait`; whatever it is, the connection is handed over with it.
pub fn upgrade(
    port: u16,
    path: &str,
    bearer: Option<&str>,
    key: &str,
    headers: &[(&str, &str)],
    (connect, wait): (Duration, Duration),
) -> Result<Upgraded, LoopbackError> {
    let has_control = |text: &str| text.chars().any(char::is_control);
    if !path.starts_with('/')
        || path.chars().any(|c| c.is_whitespace() || c.is_control())
        || bearer.is_some_and(has_control)
        || has_control(key)
        || headers.iter().any(|(name, value)| {
            name.is_empty()
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || has_control(value)
        })
    {
        return Err(LoopbackError::Path);
    }
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, connect).map_err(failed)?;
    let mut head = format!(
        "GET {path} HTTP/1.1\r\nhost: {address}\r\nupgrade: websocket\r\nconnection: Upgrade\r\n\
         sec-websocket-version: 13\r\nsec-websocket-key: {key}\r\n"
    );
    if let Some(bearer) = bearer {
        let _ = write!(head, "authorization: Bearer {bearer}\r\n");
    }
    for (name, value) in headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    head.push_str("\r\n");
    stream
        .set_write_timeout(Some(wait.max(Duration::from_millis(1))))
        .map_err(failed)?;
    stream.write_all(head.as_bytes()).map_err(failed)?;
    stream.flush().map_err(failed)?;

    let deadline = Instant::now() + wait;
    let mut raw = Vec::new();
    let mut buffer = [0_u8; 4096];
    let end = loop {
        if let Some(end) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
            break end;
        }
        if raw.len() > HEAD_BYTES {
            return Err(LoopbackError::NotHttp);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(LoopbackError::TimedOut);
        }
        stream.set_read_timeout(Some(left)).map_err(failed)?;
        match stream.read(&mut buffer) {
            Ok(0) => return Err(LoopbackError::Closed),
            Ok(read) => raw.extend_from_slice(&buffer[..read]),
            Err(error) => return Err(failed(error)),
        }
    };
    let text = std::str::from_utf8(&raw[..end]).map_err(|_| LoopbackError::NotHttp)?;
    let mut lines = text.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| {
            let mut words = line.split(' ');
            words
                .next()
                .filter(|version| version.starts_with("HTTP/1."))?;
            words.next()?.parse().ok()
        })
        .ok_or(LoopbackError::NotHttp)?;
    let mut answered = Vec::new();
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(LoopbackError::NotHttp)?;
        answered.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
    }
    Ok(Upgraded {
        status,
        headers: answered,
        stream: Duplex {
            stream,
            pending: raw[end + 4..].to_vec(),
        },
    })
}

/// Standard base 64 with padding (RFC 4648 §4).
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let word = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for at in 0..4 {
            if at <= chunk.len() {
                out.push(char::from(ALPHABET[(word >> (18 - 6 * at) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// SHA-1 (FIPS 180-4), for the one use RFC 6455 makes of it: the accept key, which is no
/// secret and needs no strength.
// The names are the specification's own: a to e are its working variables.
#[allow(clippy::many_single_char_names)]
fn sha1(message: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let mut padded = message.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&((message.len() as u64) * 8).to_be_bytes());
    for block in padded.chunks(64) {
        let mut words = [0_u32; 80];
        for (at, word) in block.chunks(4).enumerate() {
            words[at] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for at in 16..80 {
            words[at] =
                (words[at - 3] ^ words[at - 8] ^ words[at - 14] ^ words[at - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (at, word) in words.iter().enumerate() {
            let (f, k) = match at {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        for (held, add) in state.iter_mut().zip([a, b, c, d, e]) {
            *held = held.wrapping_add(add);
        }
    }
    let mut out = [0_u8; 20];
    for (at, word) in state.iter().enumerate() {
        out[at * 4..at * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_accept_is_the_rfcs_own() {
        // RFC 6455 §1.3's own example.
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
        // FIPS 180-4's examples of SHA-1.
        let hex = |bytes: [u8; 20]| {
            bytes.iter().fold(String::new(), |mut text, byte| {
                let _ = write!(text, "{byte:02x}");
                text
            })
        };
        assert_eq!(
            hex(sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(hex(sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            hex(sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        assert_eq!(
            opening_key(|bytes| *bytes = [0; 16]),
            "AAAAAAAAAAAAAAAAAAAAAA=="
        );
    }

    use std::net::TcpListener;

    use super::*;

    const LIMITS: LoopbackLimits = LoopbackLimits {
        connect: Duration::from_secs(2),
        total: Duration::from_secs(5),
        body_bytes: 1024,
    };

    const GET: LoopbackRequest<'static> = LoopbackRequest {
        method: LoopbackMethod::Get,
        path: "/x",
        bearer: None,
        content_type: None,
        accept: None,
        body: b"",
    };

    #[test]
    fn an_asking_is_given_up_within_a_poll_of_its_cancel_flag_being_set() {
        // A program that accepts and never answers, for as long as the test holds it.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("address").port();
        let held = std::thread::spawn(move || listener.accept().map(|(stream, _)| stream));
        let limits = LoopbackLimits {
            connect: Duration::from_secs(2),
            total: Duration::from_secs(600),
            body_bytes: 1024,
        };
        let cancel = AtomicBool::new(false);
        let (set_after, began) = (Duration::from_millis(300), Instant::now());
        let answer = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(set_after);
                cancel.store(true, Ordering::Relaxed);
            });
            ask_unless(port, &GET, &limits, &cancel)
        });
        let took = began.elapsed();
        assert!(
            matches!(answer, Err(LoopbackError::Cancelled)),
            "{answer:?}"
        );
        assert!(took >= set_after, "{took:?}");
        // One poll, and what a loaded machine adds to it.
        assert!(
            took < set_after + CANCEL_POLL + Duration::from_secs(2),
            "{took:?}"
        );
        // A flag that is already set opens no connection at all.
        let nobody = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let unused = nobody.local_addr().expect("address").port();
        nobody.set_nonblocking(true).expect("nonblocking");
        assert!(matches!(
            ask_unless(unused, &GET, &limits, &cancel),
            Err(LoopbackError::Cancelled)
        ));
        assert!(nobody.accept().is_err(), "a cancelled asking connected");
        drop(held.join());
    }

    /// A listener on the loopback address that answers one connection with `answer` and
    /// returns what it was sent.
    fn one_answer(answer: &'static [u8]) -> (u16, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("address").port();
        let served = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut received = Vec::new();
            let mut buffer = [0_u8; 4096];
            while !received.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).expect("read");
                if read == 0 {
                    break;
                }
                received.extend_from_slice(&buffer[..read]);
            }
            stream.write_all(answer).expect("write");
            String::from_utf8_lossy(&received).into_owned()
        });
        (port, served)
    }

    #[test]
    fn an_answer_with_a_length_is_read_and_the_request_is_what_was_asked() {
        let (port, served) = one_answer(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
        let request = LoopbackRequest {
            bearer: Some("a-credential"),
            ..GET
        };
        let answer = ask(port, &request, &LIMITS).expect("an answer");
        assert_eq!((answer.status, answer.body.as_slice()), (200, &b"ok"[..]));
        let sent = served.join().expect("served");
        assert!(sent.starts_with("GET /x HTTP/1.1\r\n"), "{sent}");
        assert!(
            sent.contains("authorization: Bearer a-credential\r\n"),
            "{sent}"
        );
        assert!(sent.contains("connection: close\r\n"), "{sent}");
    }

    #[test]
    fn an_answer_in_chunks_is_put_together() {
        let (port, _served) = one_answer(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\none\r\n4\r\n two\r\n0\r\n\r\n",
        );
        let answer = ask(port, &GET, &LIMITS).expect("an answer");
        assert_eq!(answer.body, b"one two");
    }

    #[test]
    fn a_redirect_is_returned_and_not_followed() {
        let (port, _served) =
            one_answer(b"HTTP/1.1 302 Found\r\nLocation: http://elsewhere.invalid/\r\nContent-Length: 0\r\n\r\n");
        let answer = ask(port, &GET, &LIMITS).expect("an answer");
        assert_eq!(answer.status, 302);
    }

    #[test]
    fn nothing_listening_is_refused_which_is_not_yet() {
        let port = {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
            listener.local_addr().expect("address").port()
        };
        // Windows tries a closed port again for about two seconds before it says "refused";
        // with less time than that to connect, the same thing shows as a timeout. Both are
        // "not yet" to a caller that waits for a program.
        let began = Instant::now();
        let answer = ask(port, &GET, &LIMITS);
        assert!(
            matches!(
                answer,
                Err(LoopbackError::Refused | LoopbackError::TimedOut)
            ),
            "{answer:?}"
        );
        assert!(began.elapsed() < Duration::from_secs(4));
    }

    #[test]
    fn a_body_over_the_bound_is_an_error_and_not_a_cut_answer() {
        let (port, _served) = one_answer(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n12345");
        let limits = LoopbackLimits {
            body_bytes: 4,
            ..LIMITS
        };
        assert!(matches!(
            ask(port, &GET, &limits),
            Err(LoopbackError::TooLarge)
        ));
    }

    #[test]
    fn a_program_that_never_answers_is_not_waited_for_past_its_time() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("address").port();
        let limits = LoopbackLimits {
            total: Duration::from_millis(200),
            ..LIMITS
        };
        let began = Instant::now();
        assert!(matches!(
            ask(port, &GET, &limits),
            Err(LoopbackError::TimedOut)
        ));
        assert!(began.elapsed() < Duration::from_secs(3));
        drop(listener);
    }

    #[test]
    fn a_path_that_could_carry_a_second_request_is_refused() {
        for path in ["x", "/a b", "/a\r\nhost: elsewhere", ""] {
            let request = LoopbackRequest { path, ..GET };
            assert!(
                matches!(ask(1, &request, &LIMITS), Err(LoopbackError::Path)),
                "{path:?}"
            );
        }
    }

    #[test]
    fn what_is_not_http_is_said_to_be_so() {
        let (port, _served) = one_answer(b"hello\r\n\r\n");
        assert!(matches!(
            ask(port, &GET, &LIMITS),
            Err(LoopbackError::NotHttp)
        ));
    }

    // ── an answer read as it arrives ─────────────────────────────────────────

    /// A listener that plays `script` on one connection: each step is some bytes to write and
    /// a pause after them. The connection is closed at the end.
    fn scripted(script: Vec<(&'static [u8], u64)>) -> u16 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("address").port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut received = Vec::new();
            let mut buffer = [0_u8; 4096];
            while !received.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).expect("read");
                if read == 0 {
                    return;
                }
                received.extend_from_slice(&buffer[..read]);
            }
            for (bytes, pause_ms) in script {
                if stream.write_all(bytes).is_err() {
                    return;
                }
                let _ = stream.flush();
                std::thread::sleep(Duration::from_millis(pause_ms));
            }
        });
        port
    }

    const SHORT: Duration = Duration::from_millis(50);
    const LONG: Duration = Duration::from_secs(5);

    fn open(port: u16) -> Exchange {
        begin(port, &GET, LONG, LONG).expect("the request is sent")
    }

    /// Reads the body to its end, or to the error that ends it.
    fn drain(exchange: &mut Exchange) -> (Vec<u8>, Result<(), LoopbackError>) {
        let mut body = Vec::new();
        let mut buffer = [0_u8; 64];
        loop {
            match exchange.read(&mut buffer, LONG) {
                Ok(BodyRead::Bytes(read)) => body.extend_from_slice(&buffer[..read]),
                Ok(BodyRead::NotYet) => {}
                Ok(BodyRead::End) => return (body, Ok(())),
                Err(error) => return (body, Err(error)),
            }
        }
    }

    #[test]
    fn the_head_is_not_yet_until_it_is_there_and_the_first_piece_comes_before_the_last() {
        let port = scripted(vec![
            (b"", 300),
            (b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n", 0),
            (b"5\r\nfirst\r\n", 600),
            (b"4\r\nlast\r\n0\r\n\r\n", 0),
        ]);
        let mut exchange = open(port);
        assert_eq!(
            exchange.head(SHORT).expect("no error"),
            None,
            "nothing has come yet"
        );
        let began = Instant::now();
        let head = loop {
            if let Some(head) = exchange.head(SHORT).expect("no error") {
                break head;
            }
            assert!(began.elapsed() < LONG);
        };
        assert_eq!(head.status, 200);
        assert_eq!(head.content_type.as_deref(), Some("text/event-stream"));
        assert_eq!(head.content_length, None);

        let mut buffer = [0_u8; 64];
        let first = loop {
            match exchange.read(&mut buffer, SHORT).expect("no error") {
                BodyRead::Bytes(read) => break buffer[..read].to_vec(),
                BodyRead::NotYet => {}
                BodyRead::End => panic!("the body ended before its first piece"),
            }
        };
        assert_eq!(first, b"first");
        // The last piece is still half a second away: the first was handed on as it came.
        assert_eq!(
            exchange.read(&mut buffer, SHORT).expect("no error"),
            BodyRead::NotYet
        );
        let (rest, ended) = drain(&mut exchange);
        assert_eq!(rest, b"last");
        assert!(ended.is_ok(), "the last chunk came: {ended:?}");
        assert_eq!(
            exchange.read(&mut buffer, SHORT).expect("no error"),
            BodyRead::End
        );
    }

    #[test]
    fn a_program_that_closes_short_of_what_it_promised_is_said_to_have_closed() {
        // In the middle of a body that comes in chunks.
        let port = scripted(vec![(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nfirst\r\n",
            0,
        )]);
        let mut exchange = open(port);
        assert!(exchange.head(LONG).expect("no error").is_some());
        let (body, ended) = drain(&mut exchange);
        assert_eq!(body, b"first", "what came is handed on");
        assert!(matches!(ended, Err(LoopbackError::Closed)), "{ended:?}");

        // Short of a stated length.
        let port = scripted(vec![(
            b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nfour",
            0,
        )]);
        let mut exchange = open(port);
        assert!(exchange.head(LONG).expect("no error").is_some());
        let (body, ended) = drain(&mut exchange);
        assert_eq!(body, b"four");
        assert!(matches!(ended, Err(LoopbackError::Closed)), "{ended:?}");

        // Before a byte of an answer.
        let port = scripted(vec![]);
        let mut exchange = open(port);
        let began = Instant::now();
        let closed = loop {
            match exchange.head(SHORT) {
                Ok(None) => assert!(began.elapsed() < LONG),
                other => break other,
            }
        };
        assert!(matches!(closed, Err(LoopbackError::Closed)), "{closed:?}");
    }

    #[test]
    fn a_body_with_no_stated_end_ends_when_the_program_closes() {
        let port = scripted(vec![(b"HTTP/1.1 200 OK\r\n\r\nall of it", 0)]);
        let mut exchange = open(port);
        let head = exchange.head(LONG).expect("no error").expect("a head");
        assert_eq!((head.content_type, head.content_length), (None, None));
        let (body, ended) = drain(&mut exchange);
        assert_eq!(body, b"all of it");
        assert!(ended.is_ok());
    }

    #[test]
    fn dropping_an_exchange_closes_the_connection() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("address").port();
        let exchange = open(port);
        let (mut served, _) = listener.accept().expect("accept");
        drop(exchange);
        // The program sees its client go: the request, and then the end of the stream.
        served.set_read_timeout(Some(LONG)).expect("a read timeout");
        let mut received = Vec::new();
        let ended = served.read_to_end(&mut received);
        assert!(
            ended.is_ok() || received.starts_with(b"GET /x"),
            "{ended:?}"
        );
    }

    #[test]
    fn the_accept_header_is_the_callers_or_any() {
        let (port, served) = one_answer(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        let request = LoopbackRequest {
            accept: Some("text/event-stream"),
            ..GET
        };
        ask(port, &request, &LIMITS).expect("an answer");
        assert!(
            served
                .join()
                .expect("served")
                .contains("accept: text/event-stream\r\n")
        );
        let (port, served) = one_answer(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
        ask(port, &GET, &LIMITS).expect("an answer");
        assert!(served.join().expect("served").contains("accept: */*\r\n"));
    }
}
