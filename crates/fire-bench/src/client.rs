// SPDX-License-Identifier: Apache-2.0
//! One request through Fire's own endpoint, timed where a client sees it (spec F06,
//! D-F06-28, D-F06-85).
//!
//! Time to first token and the length of a stream are defined over what this socket sees:
//! the moment the request has been written, the first byte of the answer's body, its last.
//! The answer's bytes are counted and dropped; nothing of them is kept, but for the first few
//! a test reads a length or a job's state from, in memory and for as long as it reads them.

use std::time::{Duration, Instant};

use fire_net::loopback::{self, BodyRead, LoopbackMethod, LoopbackRequest};

/// The path of the endpoint's chat route, as a client asks it.
const CHAT_PATH: &str = "/v1/chat/completions";

/// Where the run's endpoint is, the key that opens it and the model it serves: exactly what
/// a run hands a request that goes through its endpoint.
#[derive(Clone, Copy)]
pub struct Through<'a> {
    /// The loopback port the endpoint listens on.
    pub port: u16,
    /// The key, presented as a client presents one.
    pub key: &'a str,
    /// The model the requests name.
    pub model: &'a str,
}

impl std::fmt::Debug for Through<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Through")
            .field("port", &self.port)
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

/// How long a request of a benchmark may take. These bound a client's patience, not a
/// machine's speed: a request that passes one is a failed request, with no figure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// To open the connection and write the request.
    pub connect: Duration,
    /// From the request having been written to the first byte of the answer.
    pub first_byte: Duration,
    /// The whole answer: the bound on one request's time. When it passes the request is
    /// ended, whatever the engine is doing, and its sample is kept marked cut.
    pub total: Duration,
    /// The whole of a job, from its submit to the reading that says it ended (spec F06,
    /// D-F06-71, D-F06-86): a video on a slow machine takes longer than any request.
    pub total_job: Duration,
}

impl Default for Limits {
    /// Five minutes for a request, its first byte included (spec F06, D-F06-39): every
    /// request is bounded in tokens too (`run::request_body`), and no test of a profile asks
    /// for more than a few hundred, so an answer still coming after that is an engine that is
    /// not stopping. A benchmark of twelve requests is then over in an hour at the very most.
    /// An hour for a job.
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(2),
            first_byte: Duration::from_mins(5),
            total: Duration::from_mins(5),
            total_job: Duration::from_hours(1),
        }
    }
}

/// What the client saw of one request.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Seen {
    /// The status of the answer. `None`: none came.
    pub(crate) status: Option<u16>,
    /// From the request written to the first byte of the body.
    pub(crate) first_byte: Option<Duration>,
    /// From the first byte of the body to its last.
    pub(crate) stream: Option<Duration>,
    /// From the request written to the last byte of the body: the answer whole.
    pub(crate) answer: Option<Duration>,
    /// Whether the answer's head named it a stream of events (`text/event-stream`). An answer
    /// that is not one came in one piece however its bytes arrived.
    pub(crate) events: bool,
    /// Whether the bound on the request's time ended it before the answer did.
    pub(crate) cut: bool,
    /// The first bytes of the body, as many as the request asked to keep: a header a length is
    /// read from, a job's document. Empty: none were asked for.
    pub(crate) kept: Vec<u8>,
    /// How many bytes the body had.
    pub(crate) bytes: u64,
}

/// The media type of an answer that is a stream of events.
const EVENT_STREAM: &str = "text/event-stream";

/// Whether a head's media type is a stream of events, its parameters aside.
fn is_event_stream(content_type: Option<&str>) -> bool {
    content_type
        .and_then(|kind| kind.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case(EVENT_STREAM))
}

/// One request of a test: what is sent, where, and how much of the answer is kept to be read.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asking<'a> {
    pub(crate) method: LoopbackMethod,
    pub(crate) path: &'a str,
    pub(crate) content_type: Option<&'a str>,
    pub(crate) accept: Option<&'a str>,
    pub(crate) body: &'a [u8],
    /// How many of the answer's first bytes are kept.
    pub(crate) keep: usize,
}

/// Sends one request for a streamed chat answer and reads the answer to its end.
pub(crate) fn ask(through: &Through<'_>, body: &[u8], limits: &Limits) -> Seen {
    exchange(
        through,
        &Asking {
            method: LoopbackMethod::Post,
            path: CHAT_PATH,
            content_type: Some("application/json"),
            accept: Some(EVENT_STREAM),
            body,
            keep: 0,
        },
        limits,
    )
}

/// Sends `asking` through the endpoint and reads the answer to its end, within `limits`.
pub(crate) fn exchange(through: &Through<'_>, asking: &Asking<'_>, limits: &Limits) -> Seen {
    let request = LoopbackRequest {
        method: asking.method,
        path: asking.path,
        bearer: Some(through.key),
        content_type: asking.content_type,
        accept: asking.accept,
        body: asking.body,
    };
    let Ok(mut exchange) = loopback::begin(through.port, &request, limits.connect, limits.connect)
    else {
        return Seen::default();
    };
    let written = Instant::now();
    let give_up = written + limits.total;
    let left = |until: Instant| until.saturating_duration_since(Instant::now());

    let first_byte_by = written + limits.first_byte.min(limits.total);
    let head = loop {
        if left(first_byte_by).is_zero() {
            return Seen {
                cut: true,
                ..Seen::default()
            };
        }
        match exchange.head(left(first_byte_by)) {
            Ok(Some(head)) => break head,
            Ok(None) => {}
            Err(_) => return Seen::default(),
        }
    };
    let mut seen = Seen {
        status: Some(head.status),
        events: is_event_stream(head.content_type.as_deref()),
        ..Seen::default()
    };

    let mut buffer = [0_u8; 8192];
    let mut first: Option<Instant> = None;
    let mut last: Option<Instant> = None;
    loop {
        let until = if first.is_some() {
            give_up
        } else {
            first_byte_by
        };
        if left(until).is_zero() {
            // The answer is still coming, or has not begun: the bound ends it here. Dropping
            // the exchange closes the connection, and the endpoint then closes the engine's.
            seen.cut = true;
            seen.kept.clear();
            break;
        }
        match exchange.read(&mut buffer, left(until)) {
            Ok(BodyRead::Bytes(read)) if read > 0 => {
                let now = Instant::now();
                first.get_or_insert(now);
                last = Some(now);
                seen.bytes = seen.bytes.saturating_add(read as u64);
                let room = asking.keep.saturating_sub(seen.kept.len()).min(read);
                seen.kept.extend_from_slice(&buffer[..room]);
            }
            Ok(BodyRead::Bytes(_) | BodyRead::NotYet) => {}
            Ok(BodyRead::End) => {
                let ended = Instant::now();
                seen.first_byte = first.map(|first| first.duration_since(written));
                seen.stream = first
                    .zip(last)
                    .map(|(first, last)| last.duration_since(first));
                seen.answer = Some(last.unwrap_or(ended).duration_since(written));
                break;
            }
            Err(_) => {
                seen.kept.clear();
                break;
            }
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_of_events_is_known_by_its_media_type() {
        assert!(is_event_stream(Some("text/event-stream")));
        assert!(is_event_stream(Some("Text/Event-Stream; charset=utf-8")));
        assert!(!is_event_stream(Some("application/json")));
        assert!(!is_event_stream(None));
    }
}
