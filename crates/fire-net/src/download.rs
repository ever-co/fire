// SPDX-License-Identifier: Apache-2.0
//! One request of a download, and the loop that moves a body into a sink (spec F05, §10).
//!
//! The client beside this module fetches a small file whole, follows redirects itself and
//! gives up after a fixed time. None of the three can stay for a download of several
//! gibibytes from a host a signed policy names (spec F04, `AR-F03-5`), so a download is made
//! of two smaller things, and the caller holds the loop between them:
//!
//! - [`Transport::open`] makes **one** request — the whole file, or the rest of it from a byte
//!   offset under a condition — and answers with the body unread, or with the address a
//!   redirect names. **It never follows a redirect.** Whether the next address may be asked is
//!   a judgement out of signed data, and that is the caller's, before every request;
//! - [`stream`] moves a body into a [`Sink`] block by block, with no limit on how long the
//!   whole may take. What bounds it instead: something must arrive within [`Pace::idle`], no
//!   more than [`Pace::rate`] may arrive per second, and a cancel flag is read between blocks
//!   and while nothing arrives.
//!
//! A transport is a trait, so a test scripts every failure and a folder can stand in for a
//! host, without a network.
//!
//! No proxy is read from the environment here (spec F05, D-F05-32): a download goes to the
//! host the caller named, directly.

use std::fmt;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::client::{is_https, map};
use crate::error::{NetError, Result};

/// How often a wait looks at the cancel flag.
const TICK: Duration = Duration::from_millis(100);

/// One request of a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request<'a> {
    /// The address. It must be `https`.
    pub url: &'a str,
    /// The byte the body should begin at. Nought asks for the whole file.
    pub offset: u64,
    /// The validator the first part of the file was served with, exactly as the server gave
    /// it: the range is then asked for only if the file is still that file. Absent: the range
    /// is asked for without a condition. It is read only when `offset` is above nought.
    pub if_range: Option<&'a str>,
}

/// What a server answered, before any byte of its body is read.
pub enum Opened {
    /// A body follows.
    Body {
        /// The byte the body begins at. Nought: the server is sending the whole file, whatever
        /// was asked — the file changed, or the server does not serve ranges.
        from: u64,
        /// How long the whole file is, in bytes. Absent: the server did not say.
        total: Option<u64>,
        /// What to resume against later, exactly as the server gave it: a strong entity tag,
        /// else a modification date. Absent: it gave neither.
        validator: Option<String>,
        /// The body, unread.
        body: Box<dyn Read + Send>,
    },
    /// The server named another address. Nothing was followed: the caller decides whether the
    /// address may be asked, and asks.
    Redirect {
        /// The address, made absolute against the one that was asked.
        to: String,
    },
}

impl fmt::Debug for Opened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Body {
                from,
                total,
                validator,
                ..
            } => f
                .debug_struct("Body")
                .field("from", from)
                .field("total", total)
                .field("validator", validator)
                .finish_non_exhaustive(),
            // An address a redirect names may carry a signature, so it is not shown.
            Self::Redirect { .. } => f.debug_struct("Redirect").finish_non_exhaustive(),
        }
    }
}

/// Something that makes one request of a download.
pub trait Transport {
    /// Makes the request and answers with its body unread, or with a redirect it did not
    /// follow. A status that is not a success is [`NetError::Status`].
    fn open(&self, request: &Request<'_>) -> Result<Opened>;
}

/// The transport over HTTPS: Fire's own client, with its root certificates compiled in.
#[derive(Debug, Clone)]
pub struct HttpsTransport {
    agent: ureq::Agent,
    plain_loopback: bool,
}

impl HttpsTransport {
    /// A transport that identifies itself as `user_agent`. The connection, its handshake
    /// included, must be made within `connect`; the answer must begin within `idle`. The body
    /// has no limit here: [`stream`] bounds it.
    ///
    /// The user agent is Fire's own name and version and nothing else.
    pub fn new(user_agent: impl Into<String>, connect: Duration, idle: Duration) -> Self {
        Self::build(user_agent.into(), connect, idle, false)
    }

    /// A transport that also opens a plain `http` address **on the loopback address**, for a
    /// test whose server is inside the test. It opens nothing else that is not `https`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn plain_loopback(
        user_agent: impl Into<String>,
        connect: Duration,
        idle: Duration,
    ) -> Self {
        Self::build(user_agent.into(), connect, idle, true)
    }

    fn build(user_agent: String, connect: Duration, idle: Duration, plain_loopback: bool) -> Self {
        let config = ureq::Agent::config_builder()
            .https_only(!plain_loopback)
            .user_agent(user_agent)
            // A download goes to the host that was named, directly: no proxy is read from the
            // environment.
            .proxy(None)
            .timeout_resolve(Some(connect))
            .timeout_connect(Some(connect))
            .timeout_recv_response(Some(idle))
            // A redirect is handed back, never followed, and a status is read here.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
            plain_loopback,
        }
    }

    fn opens(&self, url: &str) -> bool {
        is_https(url) || (self.plain_loopback && is_plain_loopback(url))
    }
}

impl Transport for HttpsTransport {
    fn open(&self, request: &Request<'_>) -> Result<Opened> {
        let url = request.url;
        if !self.opens(url) {
            return Err(NetError::NotHttps(url.to_owned()));
        }
        // The bytes are compared with a digest, so they are asked for as they are stored.
        let mut call = self.agent.get(url).header("accept-encoding", "identity");
        if request.offset > 0 {
            call = call.header("range", format!("bytes={}-", request.offset));
            if let Some(validator) = request.if_range {
                call = call.header("if-range", validator);
            }
        }
        let response = call.call().map_err(|error| map(url, error))?;
        let status = response.status().as_u16();
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(|value| value.trim().to_owned())
        };
        let refused = || NetError::Status {
            url: url.to_owned(),
            status,
        };
        match status {
            200 => Ok(Opened::Body {
                from: 0,
                total: header("content-length").and_then(|length| length.parse().ok()),
                validator: validator(header("etag"), header("last-modified")),
                body: Box::new(response.into_body().into_reader()),
            }),
            206 => {
                let (from, total) = header("content-range")
                    .as_deref()
                    .and_then(content_range)
                    .ok_or_else(refused)?;
                Ok(Opened::Body {
                    from,
                    total,
                    validator: validator(header("etag"), header("last-modified")),
                    body: Box::new(response.into_body().into_reader()),
                })
            }
            301 | 302 | 303 | 307 | 308 => header("location")
                .and_then(|location| resolve(url, &location))
                .map(|to| Opened::Redirect { to })
                .ok_or_else(refused),
            _ => Err(refused()),
        }
    }
}

/// Whether an address is plain `http` on the loopback address.
pub(crate) fn is_plain_loopback(url: &str) -> bool {
    url.strip_prefix("http://").is_some_and(|rest| {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        // A name before an `@` is not the host: the host is what follows it.
        let host = if authority.starts_with('[') {
            authority.split_inclusive(']').next().unwrap_or(authority)
        } else {
            authority.split(':').next().unwrap_or(authority)
        };
        !authority.contains('@') && (host == "127.0.0.1" || host == "[::1]")
    })
}

/// What a download may be resumed against: a strong entity tag, else a modification date. A
/// weak tag says the file is "about the same", which is not enough to join two parts of it.
fn validator(etag: Option<String>, last_modified: Option<String>) -> Option<String> {
    etag.filter(|tag| tag.starts_with('"') && tag.len() > "\"\"".len())
        .or(last_modified.filter(|date| !date.is_empty()))
}

/// The first byte and the total of a `Content-Range`: `bytes <from>-<to>/<total>`. A total
/// written `*` is absent.
fn content_range(value: &str) -> Option<(u64, Option<u64>)> {
    let (range, total) = value.strip_prefix("bytes ")?.split_once('/')?;
    let (from, _) = range.split_once('-')?;
    let total = match total.trim() {
        "*" => None,
        stated => Some(stated.parse().ok()?),
    };
    Some((from.trim().parse().ok()?, total))
}

/// The address a `Location` names, made absolute against the address that was asked.
fn resolve(base: &str, location: &str) -> Option<String> {
    if location.is_empty() {
        return None;
    }
    if location.contains("://") {
        return Some(location.to_owned());
    }
    let scheme_end = base.find("://")? + "://".len();
    let path_start = base[scheme_end..]
        .find(['/', '?', '#'])
        .map_or(base.len(), |at| scheme_end + at);
    let origin = &base[..path_start];
    if let Some(rest) = location.strip_prefix("//") {
        return Some(format!("{}//{rest}", &base[..scheme_end - "//".len()]));
    }
    if location.starts_with('/') {
        return Some(format!("{origin}{location}"));
    }
    // Relative to the folder of the address that was asked.
    let path = base[path_start..]
        .split(['?', '#'])
        .next()
        .unwrap_or_default();
    let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
    Some(format!("{origin}{folder}/{location}"))
}

/// How a body is paced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pace {
    /// How long nothing may arrive before the stream ends with a timeout. It bounds a stall,
    /// not the download: a body may take as long as it takes while bytes keep arriving.
    pub idle: Duration,
    /// The most that may arrive per second, in bytes. Absent: no cap.
    pub rate: Option<u64>,
    /// How much is read at once, in bytes: the size of one block, and so how often the cancel
    /// flag and the cap are looked at.
    pub block_bytes: usize,
}

/// Where the bytes of a body go.
pub trait Sink {
    /// Takes one block. An error ends the stream and is handed back as it is.
    fn write(&mut self, block: &[u8]) -> std::io::Result<()>;
}

impl Sink for Vec<u8> {
    fn write(&mut self, block: &[u8]) -> std::io::Result<()> {
        self.extend_from_slice(block);
        Ok(())
    }
}

/// Why a stream ended before its body did.
#[derive(Debug)]
pub enum StreamError {
    /// The body could not be read: nothing arrived within [`Pace::idle`], or the line went
    /// away.
    Net(NetError),
    /// The sink refused a block. The error is the sink's own, untouched.
    Sink(std::io::Error),
    /// The cancel flag was set.
    Cancelled,
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Net(error) => error.fmt(f),
            Self::Sink(error) => write!(f, "the bytes could not be written: {error}"),
            Self::Cancelled => f.write_str("the download was cancelled"),
        }
    }
}

impl std::error::Error for StreamError {}

/// Moves `body` into `sink` block by block, and returns how many bytes it moved.
///
/// The whole has no time limit. It ends early, with what was moved already in the sink, when
/// nothing arrives for [`Pace::idle`], when the line goes away, when the sink refuses a block,
/// or when `cancel` is set — which is looked at between blocks and, while nothing arrives,
/// every tenth of a second, so a stalled line does not hold a cancel.
///
/// The body is read on a thread of its own, because a read that is waiting cannot be ended
/// from here. A body that stalled is abandoned and not joined: its thread ends when its
/// connection does. `url` is only what an error names.
pub fn stream(
    url: &str,
    body: Box<dyn Read + Send>,
    sink: &mut dyn Sink,
    pace: &Pace,
    cancel: &AtomicBool,
) -> std::result::Result<u64, StreamError> {
    let unreachable = |detail: String| {
        StreamError::Net(NetError::Unreachable {
            url: url.to_owned(),
            detail,
        })
    };
    let block_bytes = pace.block_bytes.max(1);
    let (blocks, arrived) = mpsc::sync_channel::<std::io::Result<Vec<u8>>>(1);
    std::thread::Builder::new()
        .name("fire-net-body".to_owned())
        .spawn(move || read_blocks(body, block_bytes, &blocks))
        .map_err(|error| unreachable(error.to_string()))?;

    let started = Instant::now();
    let mut moved: u64 = 0;
    let mut silent = Duration::ZERO;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(StreamError::Cancelled);
        }
        match arrived.recv_timeout(TICK) {
            // An empty block is how the reader says the body ended.
            Ok(Ok(block)) if block.is_empty() => return Ok(moved),
            Ok(Ok(block)) => {
                sink.write(&block).map_err(StreamError::Sink)?;
                moved = moved.saturating_add(block.len() as u64);
                silent = Duration::ZERO;
                if let Some(rate) = pace.rate
                    && !wait_for_rate(started, moved, rate, cancel)
                {
                    return Err(StreamError::Cancelled);
                }
            }
            Ok(Err(error)) => {
                return Err(match error.kind() {
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
                        StreamError::Net(NetError::Timeout {
                            url: url.to_owned(),
                        })
                    }
                    _ => unreachable(first_line(&error.to_string())),
                });
            }
            Err(RecvTimeoutError::Timeout) => {
                silent += TICK;
                if silent >= pace.idle {
                    return Err(StreamError::Net(NetError::Timeout {
                        url: url.to_owned(),
                    }));
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(unreachable("the body ended without saying so".to_owned()));
            }
        }
    }
}

/// Reads a body block by block into a channel, until it ends, fails, or nobody listens.
fn read_blocks(
    mut body: Box<dyn Read + Send>,
    block_bytes: usize,
    blocks: &mpsc::SyncSender<std::io::Result<Vec<u8>>>,
) {
    loop {
        let mut block = vec![0_u8; block_bytes];
        match body.read(&mut block) {
            Ok(read) => {
                block.truncate(read);
                if blocks.send(Ok(block)).is_err() || read == 0 {
                    return;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => {
                let _ = blocks.send(Err(error));
                return;
            }
        }
    }
}

/// Waits until `moved` bytes are no more than `rate` allows since `started`. `false`: the
/// cancel flag was set while waiting.
fn wait_for_rate(started: Instant, moved: u64, rate: u64, cancel: &AtomicBool) -> bool {
    let nanos = u128::from(moved) * Duration::from_secs(1).as_nanos() / u128::from(rate.max(1));
    let due = Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX));
    loop {
        if cancel.load(Ordering::SeqCst) {
            return false;
        }
        let Some(left) = due.checked_sub(started.elapsed()) else {
            return true;
        };
        std::thread::sleep(left.min(TICK));
    }
}

/// The first line of a message, short enough for a journal.
fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or("the connection failed");
    line.chars().take(200).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn pace() -> Pace {
        Pace {
            idle: Duration::from_secs(5),
            rate: None,
            block_bytes: 16,
        }
    }

    /// A body that gives some bytes and then an error, as a line that goes away does.
    struct Breaks {
        left: usize,
    }

    impl Read for Breaks {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            if self.left == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionReset,
                    "the line went away\nand more that nobody needs",
                ));
            }
            let give = self.left.min(into.len());
            into[..give].fill(7);
            self.left -= give;
            Ok(give)
        }
    }

    /// A sink that takes a number of bytes and then reports a full disk.
    struct Fills {
        room: usize,
        taken: usize,
    }

    impl Sink for Fills {
        fn write(&mut self, block: &[u8]) -> std::io::Result<()> {
            if self.taken + block.len() > self.room {
                return Err(std::io::Error::from(std::io::ErrorKind::StorageFull));
            }
            self.taken += block.len();
            Ok(())
        }
    }

    #[test]
    fn a_body_is_moved_whole_and_in_blocks() {
        let bytes: Vec<u8> = (0..100).collect();
        let mut sink = Vec::new();
        let moved = stream(
            "https://example.org/x",
            Box::new(Cursor::new(bytes.clone())),
            &mut sink,
            &pace(),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(moved, 100);
        assert_eq!(sink, bytes);
    }

    #[test]
    fn a_line_that_goes_away_keeps_what_arrived_and_says_one_line() {
        let mut sink = Vec::new();
        let error = stream(
            "https://example.org/x",
            Box::new(Breaks { left: 40 }),
            &mut sink,
            &pace(),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert_eq!(sink.len(), 40);
        let StreamError::Net(NetError::Unreachable { detail, .. }) = error else {
            panic!("a line that went away is not reached: {error:?}");
        };
        assert_eq!(detail, "the line went away");
    }

    #[test]
    fn a_sink_that_refuses_ends_the_stream_with_its_own_error() {
        let mut sink = Fills { room: 32, taken: 0 };
        let error = stream(
            "https://example.org/x",
            Box::new(Cursor::new(vec![1_u8; 100])),
            &mut sink,
            &pace(),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert_eq!(sink.taken, 32);
        assert!(
            matches!(&error, StreamError::Sink(found) if found.kind() == std::io::ErrorKind::StorageFull),
            "{error:?}"
        );
    }

    #[test]
    fn a_cancel_that_was_already_set_moves_nothing() {
        let mut sink = Vec::new();
        let error = stream(
            "https://example.org/x",
            Box::new(Cursor::new(vec![1_u8; 100])),
            &mut sink,
            &pace(),
            &AtomicBool::new(true),
        )
        .unwrap_err();
        assert!(matches!(error, StreamError::Cancelled));
        assert_eq!(sink.len(), 0);
    }

    #[test]
    fn a_redirect_is_made_absolute_against_the_address_that_was_asked() {
        let base = "https://example.org/files/a/b.bin?x=1";
        for (location, expected) in [
            (
                "https://objects.example.org/k?sig=1",
                "https://objects.example.org/k?sig=1",
            ),
            ("//objects.example.org/k", "https://objects.example.org/k"),
            ("/other/c.bin", "https://example.org/other/c.bin"),
            ("c.bin", "https://example.org/files/a/c.bin"),
        ] {
            assert_eq!(
                resolve(base, location).as_deref(),
                Some(expected),
                "{location}"
            );
        }
        assert_eq!(
            resolve("https://example.org", "/c").as_deref(),
            Some("https://example.org/c")
        );
        assert_eq!(resolve(base, ""), None);
        assert_eq!(resolve("not an address", "/c"), None);
    }

    #[test]
    fn a_range_and_a_validator_are_read_as_the_server_wrote_them() {
        assert_eq!(content_range("bytes 40-99/100"), Some((40, Some(100))));
        assert_eq!(content_range("bytes 40-99/*"), Some((40, None)));
        for refused in [
            "40-99/100",
            "bytes 40-99",
            "bytes x-99/100",
            "bytes 40-99/many",
        ] {
            assert_eq!(content_range(refused), None, "{refused}");
        }
        let tag = |text: &str| Some(text.to_owned());
        assert_eq!(validator(tag("\"v1\""), tag("a date")), tag("\"v1\""));
        // A weak tag is not something two parts of a file can be joined on.
        assert_eq!(validator(tag("W/\"v1\""), tag("a date")), tag("a date"));
        assert_eq!(validator(tag("W/\"v1\""), None), None);
        assert_eq!(validator(tag("\"\""), None), None);
        assert_eq!(validator(None, tag("")), None);
    }

    #[test]
    fn only_https_is_opened_and_plain_http_only_on_the_loopback_address() {
        let second = Duration::from_secs(1);
        let product = HttpsTransport::new("fire-test/0", second, second);
        let test = HttpsTransport::plain_loopback("fire-test/0", second, second);
        // Port 1 is one nothing listens on: an attempt to connect would fail another way.
        for (transport, url) in [
            (&product, "http://127.0.0.1:1/x"),
            (&product, "ftp://example.org/x"),
            (&product, "example.org/x"),
            (&test, "http://example.org/x"),
            (&test, "http://127.0.0.1.example.org/x"),
            (&test, "http://localhost.example.org:80/x"),
            (&test, "http://127.0.0.1:80@example.org/x"),
        ] {
            let error = transport
                .open(&Request {
                    url,
                    offset: 0,
                    if_range: None,
                })
                .unwrap_err();
            assert_eq!(error.kind(), "not-https", "{url}");
        }
        assert!(is_plain_loopback("http://127.0.0.1:8080/x"));
        assert!(is_plain_loopback("http://[::1]:8080/x"));
        assert!(is_plain_loopback("http://[::1]/x"));
        assert!(!is_plain_loopback("https://127.0.0.1/x"));
    }
}
