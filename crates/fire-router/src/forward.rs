// SPDX-License-Identifier: Apache-2.0
//! Forwarding a request to an engine and relaying its answer (spec F11, D-F11-14 to
//! D-F11-19).
//!
//! The engine is reached through `fire-net`'s loopback client and nothing else: plain HTTP to
//! `127.0.0.1` and a port, no proxy, no redirect followed (D-F11-17). What is sent is the
//! client's bytes; what is written back is the engine's bytes, each piece as it arrives. No
//! serialiser is applied to either. Headers cross by a closed list (D-F11-16): to the engine
//! go the body's media type, what the client accepts, the body's length and the engine's own
//! secret; to the client go the answer's media type and its length. The client's own
//! credential, a cookie, an origin never reach an engine, and nothing of the engine's but
//! those two reaches the client.
//!
//! Where an adapter asks for it (D-F11-44, D-F11-45), a successful answer is shaped on its way:
//! read whole and built again — mapped, or filled into the format the client asked for — or, in
//! a stream of events, each event's data mapped as it arrives. What is shaped is the [`Shape`]'s
//! to say; this module only carries it.

use std::time::{Duration, Instant};

use fire_net::loopback::{self, AnswerHead, BodyRead, Exchange, LoopbackMethod, LoopbackRequest};
use fire_state::SecretValue;
use fire_types::endpoint::RefusalReason;
use fire_types::service::UpstreamAuth;
use serde::Deserialize;

use crate::answers;
use crate::limits::Limits;
use crate::registry::Target;
use crate::router::ClientStream;

/// The media type of an answer that is a stream of events.
const EVENT_STREAM: &str = "text/event-stream";
/// The media type of an answer that is JSON.
const JSON: &str = "application/json";
/// How much of an answer's end is kept, for the length of the request, to read `usage` from.
const TAIL_BYTES: usize = 64 << 10;

/// One request to an engine.
pub(crate) struct Forward<'a> {
    pub(crate) target: &'a Target,
    pub(crate) auth: UpstreamAuth,
    /// The path the engine is asked at.
    pub(crate) path: &'a str,
    pub(crate) content_type: Option<&'a str>,
    pub(crate) accept: Option<&'a str>,
    /// The client's bytes, as they came — or as the adapter's maps and helpers left them.
    pub(crate) body: &'a [u8],
    /// What is done to a successful answer. `None`: it is relayed as it comes.
    pub(crate) shape: Option<&'a dyn Shape>,
}

/// What is done to an engine's successful answer on its way to the client (D-F11-44, D-F11-45).
pub(crate) trait Shape {
    /// Whether an answer with `head` is read whole and built again.
    fn whole(&self, head: &AnswerHead) -> bool;
    /// The client's answer — its media type and its bytes — built from the engine's whole one.
    fn build(&self, head: &AnswerHead, body: &[u8]) -> Result<(String, Vec<u8>), RefusalReason>;
    /// Whether each event of a stream is rewritten.
    fn events(&self) -> bool;
    /// One event's data, rewritten. `None`: the line is relayed as it came.
    fn event(&self, data: &[u8]) -> Option<Vec<u8>>;
}

/// What became of a forwarded request.
pub(crate) enum Outcome {
    /// Nothing was written to the client; the caller answers with this reason.
    Refused(RefusalReason),
    /// The client went away before anything was written.
    ClientGone,
    /// The engine's answer was relayed, as far as it came.
    Relayed(Relayed),
}

/// What a relayed answer leaves for the request's timing.
pub(crate) struct Relayed {
    pub(crate) status: u16,
    /// From sending the request to the first byte of the answer's body. `None`: the answer
    /// had no body, or none arrived.
    pub(crate) first_byte: Option<Duration>,
    pub(crate) bytes: u64,
    pub(crate) prompt_tokens: Option<u64>,
    pub(crate) completion_tokens: Option<u64>,
}

/// Sends `request` to its engine and relays the answer to `client` as it arrives.
pub(crate) fn forward(
    request: &Forward<'_>,
    limits: &Limits,
    client: &mut dyn ClientStream,
) -> Outcome {
    let sent = Instant::now();
    let Some(mut exchange) = ask(request, limits) else {
        return Outcome::Refused(RefusalReason::UpstreamClosed);
    };
    let head = match head_of(&mut exchange, sent, limits, client) {
        Ok(head) => head,
        Err(outcome) => return outcome,
    };
    let events = head.content_type.as_deref().is_some_and(|kind| {
        kind.get(..EVENT_STREAM.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(EVENT_STREAM))
    });
    // An engine's refusal is its own and crosses as it is; only a success is shaped.
    let shape = request.shape.filter(|_| (200..300).contains(&head.status));
    if let Some(shape) = shape.filter(|shape| shape.whole(&head)) {
        return whole(exchange, &head, shape, sent, limits, client);
    }
    let mut lines = shape
        .filter(|shape| events && shape.events())
        .map(|shape| Lines {
            shape,
            pending: Vec::new(),
        });
    // `usage` is read where the answer is JSON or a stream of events, and nowhere else: of an
    // answer of audio or an image no copy is kept at all (D-F11-42, D-F11-86).
    let counted = events || head.content_type.as_deref().is_some_and(is_json);
    let mut headers = vec![("fire-source", "engine")];
    if let Some(kind) = &head.content_type {
        headers.push(("content-type", kind.as_str()));
    }
    let mut relayed = Relayed {
        status: head.status,
        first_byte: None,
        bytes: 0,
        prompt_tokens: None,
        completion_tokens: None,
    };
    // A stream whose events are rewritten has a length nobody stated.
    let length = head.content_length.filter(|_| lines.is_none());
    if client.begin(head.status, &headers, length).is_err() {
        return Outcome::Relayed(relayed);
    }

    // The body, each piece as it arrives. Dropping the exchange, on every way out of this
    // loop, closes the connection to the engine, which is what frees its sequence.
    let mut tail = Tail::default();
    let mut buffer = vec![0_u8; 16 << 10];
    let mut last = Instant::now();
    loop {
        let cut = match exchange.read(&mut buffer, limits.client_poll) {
            Ok(BodyRead::Bytes(read)) => {
                relayed.first_byte.get_or_insert_with(|| sent.elapsed());
                last = Instant::now();
                let piece = match &mut lines {
                    Some(lines) => lines.push(&buffer[..read]),
                    None => buffer[..read].to_vec(),
                };
                if !piece.is_empty() && client.write(&piece).is_err() {
                    break;
                }
                relayed.bytes += piece.len() as u64;
                if counted {
                    tail.push(&piece);
                }
                continue;
            }
            Ok(BodyRead::End) => {
                // A line the engine did not end goes as it came.
                if let Some(rest) = lines
                    .as_mut()
                    .map(Lines::rest)
                    .filter(|rest| !rest.is_empty())
                    && client.write(&rest).is_ok()
                {
                    relayed.bytes += rest.len() as u64;
                    tail.push(&rest);
                }
                break;
            }
            Ok(BodyRead::NotYet) if client.is_gone() => break,
            Ok(BodyRead::NotYet) => {
                // Silence: before the first byte it is the engine thinking, and has the long
                // bound; in the middle of an answer it has the short one.
                let (waited, bound) = match relayed.first_byte {
                    None => (sent.elapsed(), limits.upstream_first_byte),
                    Some(_) => (last.elapsed(), limits.upstream_idle),
                };
                if waited < bound {
                    continue;
                }
                RefusalReason::UpstreamTimeout
            }
            // Closed short of what it promised, or something that is not an answer.
            Err(_) => RefusalReason::UpstreamClosed,
        };
        // The status has gone out and cannot be changed. In a stream of events Fire writes
        // one last event whose data is its own document, and closes without whatever the
        // engine would have ended with, so that a cut answer cannot be taken for a whole
        // one. An answer that is not a stream of events can only be ended.
        if events {
            let mut event = b"data: ".to_vec();
            event.extend(answers::refusal(cut).body());
            event.extend_from_slice(b"\n\n");
            if client.write(&event).is_ok() {
                relayed.bytes += event.len() as u64;
            }
        }
        break;
    }
    (relayed.prompt_tokens, relayed.completion_tokens) = tail.usage(events);
    Outcome::Relayed(relayed)
}

/// Sends `request` to its engine. `None`: the engine could not be reached.
fn ask(request: &Forward<'_>, limits: &Limits) -> Option<Exchange> {
    let bearer = match request.auth {
        UpstreamAuth::Bearer => request.target.secret.as_ref().map(SecretValue::expose),
        UpstreamAuth::None => None,
    };
    let asked = LoopbackRequest {
        method: LoopbackMethod::Post,
        path: request.path,
        bearer,
        content_type: request.content_type,
        accept: request.accept,
        body: request.body,
    };
    loopback::begin(
        request.target.port,
        &asked,
        limits.upstream_connect,
        limits.body_deadline,
    )
    .ok()
}

/// The head of the engine's answer. Until it is here the status can still be Fire's own: the
/// error is what the request comes to without one.
fn head_of(
    exchange: &mut Exchange,
    sent: Instant,
    limits: &Limits,
    client: &mut dyn ClientStream,
) -> Result<AnswerHead, Outcome> {
    loop {
        match exchange.head(limits.client_poll) {
            Ok(Some(head)) => return Ok(head),
            Ok(None) if client.is_gone() => return Err(Outcome::ClientGone),
            Ok(None) if sent.elapsed() >= limits.upstream_first_byte => {
                return Err(Outcome::Refused(RefusalReason::UpstreamTimeout));
            }
            Ok(None) => {}
            Err(_) => return Err(Outcome::Refused(RefusalReason::UpstreamClosed)),
        }
    }
}

/// Reads an answer whole and writes the one its shape builds of it. Nothing is written to the
/// client before the whole answer is here, so a failure is still Fire's own answer.
fn whole(
    mut exchange: Exchange,
    head: &AnswerHead,
    shape: &dyn Shape,
    sent: Instant,
    limits: &Limits,
    client: &mut dyn ClientStream,
) -> Outcome {
    let mut body = Vec::new();
    let mut buffer = vec![0_u8; 16 << 10];
    let mut first_byte = None;
    let mut last = Instant::now();
    loop {
        match exchange.read(&mut buffer, limits.client_poll) {
            Ok(BodyRead::Bytes(read)) => {
                first_byte.get_or_insert_with(|| sent.elapsed());
                last = Instant::now();
                body.extend_from_slice(&buffer[..read]);
                // An answer longer than any this endpoint takes is not one a shape is for.
                if body.len() as u64 > limits.max_upload_bytes {
                    return Outcome::Refused(RefusalReason::UpstreamInvalid);
                }
            }
            Ok(BodyRead::End) => break,
            Ok(BodyRead::NotYet) if client.is_gone() => return Outcome::ClientGone,
            Ok(BodyRead::NotYet) => {
                let (waited, bound) = match first_byte {
                    None => (sent.elapsed(), limits.upstream_first_byte),
                    Some(_) => (last.elapsed(), limits.upstream_idle),
                };
                if waited >= bound {
                    return Outcome::Refused(RefusalReason::UpstreamTimeout);
                }
            }
            Err(_) => return Outcome::Refused(RefusalReason::UpstreamClosed),
        }
    }
    drop(exchange);
    let (kind, built) = match shape.build(head, &body) {
        Ok(built) => built,
        Err(reason) => return Outcome::Refused(reason),
    };
    let headers = [("fire-source", "engine"), ("content-type", kind.as_str())];
    let mut relayed = Relayed {
        status: head.status,
        first_byte,
        bytes: 0,
        prompt_tokens: None,
        completion_tokens: None,
    };
    if client
        .begin(head.status, &headers, Some(built.len() as u64))
        .is_ok()
        && client.write(&built).is_ok()
    {
        relayed.bytes = built.len() as u64;
    }
    if is_json(&kind) {
        let mut tail = Tail::default();
        tail.push(&built);
        (relayed.prompt_tokens, relayed.completion_tokens) = tail.usage(false);
    }
    Outcome::Relayed(relayed)
}

/// The lines of a stream of events on their way, each event's data rewritten by its shape as
/// its line is whole: an event is never held back for the next (D-F11-44).
struct Lines<'a> {
    shape: &'a dyn Shape,
    /// The start of a line whose end has not come.
    pending: Vec<u8>,
}

impl Lines<'_> {
    /// The lines `bytes` completes, rewritten; what is left of a line waits for its end.
    fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.pending.extend_from_slice(bytes);
        let Some(last) = self.pending.iter().rposition(|byte| *byte == b'\n') else {
            return Vec::new();
        };
        let rest = self.pending.split_off(last + 1);
        let whole = std::mem::replace(&mut self.pending, rest);
        let mut out = Vec::with_capacity(whole.len());
        for line in whole.split_inclusive(|byte| *byte == b'\n') {
            out.extend(self.line(line));
        }
        out
    }

    /// One line with its end: `data:` with a JSON object rewritten, everything else as it came.
    fn line(&self, line: &[u8]) -> Vec<u8> {
        let content = line.trim_ascii_end();
        let end = &line[content.len()..];
        let rewritten = content
            .strip_prefix(b"data:")
            .and_then(|data| self.shape.event(data.trim_ascii()));
        match rewritten {
            Some(data) => [&b"data: "[..], &data, end].concat(),
            None => line.to_vec(),
        }
    }

    /// What is left: the start of a line whose end never came.
    fn rest(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pending)
    }
}

/// Whether a media type is JSON's: `application/json`, or a type whose suffix is `+json`.
fn is_json(kind: &str) -> bool {
    let essence = kind.split(';').next().unwrap_or_default().trim();
    essence.eq_ignore_ascii_case(JSON)
        || essence
            .rsplit_once('+')
            .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case("json"))
}

/// The end of what was relayed, kept to read the engine's own counts from and then dropped.
#[derive(Default)]
struct Tail {
    kept: Vec<u8>,
    /// Whether more was relayed than is kept.
    cut: bool,
}

/// The one member of an engine's answer Fire reads: what it says the request used.
#[derive(Deserialize)]
struct WithUsage {
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct Usage {
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
}

impl Tail {
    fn push(&mut self, bytes: &[u8]) {
        self.kept.extend_from_slice(bytes);
        if self.kept.len() > TAIL_BYTES {
            let over = self.kept.len() - TAIL_BYTES;
            self.kept.drain(..over);
            self.cut = true;
        }
    }

    /// The two counts the engine stated, where it stated them as whole numbers: in a whole
    /// answer, or in the last event of a stream that has them. Fire counts no token itself.
    fn usage(&self, events: bool) -> (Option<u64>, Option<u64>) {
        let read = |bytes: &[u8]| {
            serde_json::from_slice::<WithUsage>(bytes)
                .ok()?
                .usage
                .map(|usage| (usage.prompt_tokens, usage.completion_tokens))
        };
        let found = if events {
            self.kept
                .split(|byte| *byte == b'\n')
                .rev()
                .filter_map(|line| line.strip_prefix(b"data:"))
                .find_map(|data| read(data.trim_ascii()))
        } else if self.cut {
            // Only the end of a long answer is here, and an end is not an object.
            None
        } else {
            read(&self.kept)
        };
        found.unwrap_or((None, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tail(bytes: &[u8]) -> Tail {
        let mut tail = Tail::default();
        tail.push(bytes);
        tail
    }

    #[test]
    fn the_engines_counts_are_read_from_a_whole_answer_and_from_a_streams_last_event() {
        let whole = br#"{"text":"x","usage":{"prompt_tokens":4,"completion_tokens":3,"other":1}}"#;
        assert_eq!(tail(whole).usage(false), (Some(4), Some(3)));

        let stream = b"data: {\"token\":\"one\"}\n\ndata: {\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":2}}\r\n\r\ndata: something that is not an object\n\n";
        assert_eq!(tail(stream).usage(true), (Some(9), Some(2)));
    }

    #[test]
    fn no_usage_means_no_count() {
        for (bytes, events) in [
            (&br#"{"text":"x"}"#[..], false),
            (br#"{"usage":null}"#, false),
            (br#"{"usage":{"prompt_tokens":"four"}}"#, false),
            (
                br#"{"usage":{"prompt_tokens":4.5,"completion_tokens":3}}"#,
                false,
            ),
            (b"not json", false),
            (b"data: {\"token\":\"one\"}\n\n", true),
            (b"", true),
        ] {
            assert_eq!(
                tail(bytes).usage(events),
                (None, None),
                "{:?}",
                String::from_utf8_lossy(bytes)
            );
        }
        // One count stated and the other not: one is there, the other absent, not nought.
        assert_eq!(
            tail(br#"{"usage":{"completion_tokens":3}}"#).usage(false),
            (None, Some(3))
        );
    }

    #[test]
    fn json_is_its_type_or_a_type_of_its_suffix() {
        for kind in [
            "application/json",
            "Application/JSON; charset=utf-8",
            "application/problem+json",
        ] {
            assert!(is_json(kind), "{kind}");
        }
        for kind in ["audio/wav", "image/png", "text/plain", "application/jsonl"] {
            assert!(!is_json(kind), "{kind}");
        }
    }

    #[test]
    fn only_the_end_of_a_long_answer_is_kept() {
        let mut long = Tail::default();
        long.push(&vec![b'x'; TAIL_BYTES]);
        long.push(br#"{"usage":{"prompt_tokens":1,"completion_tokens":1}}"#);
        assert_eq!(long.kept.len(), TAIL_BYTES);
        assert_eq!(long.usage(false), (None, None), "an end is not an object");
        // In a stream the last event is whole even when the beginning is gone.
        let mut stream = Tail::default();
        stream.push(&vec![b'x'; TAIL_BYTES]);
        stream.push(b"\ndata: {\"usage\":{\"prompt_tokens\":1,\"completion_tokens\":2}}\n\n");
        assert_eq!(stream.usage(true), (Some(1), Some(2)));
    }
}
