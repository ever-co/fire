// SPDX-License-Identifier: Apache-2.0
//! `response_fill`: a client's format built from what the engine said, inventing no figure
//! (spec F11, D-F11-45, D-F11-94).
//!
//! Timed text — `text`, `srt`, `vtt`, `verbose_json` — is built from the engine's text and its
//! segments, each with a start, an end and a text, once `response_map` has put them at the
//! public shape's names. How a time is written in each format is structure, not knowledge of
//! any engine. An image the engine answers with as its own bytes is handed as `b64_json`.
//! `usage` is never counted: the figures the engine stated are where `response_map` put them,
//! and with none stated it is absent.

use std::fmt::Write as _;

use fire_types::endpoint::RefusalReason;
use fire_types::service::ResponseFill;

use crate::rewrite::Node;
use crate::shape;

/// A built answer: its media type and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Filled {
    /// The media type.
    pub(crate) content_type: &'static str,
    /// The body.
    pub(crate) body: Vec<u8>,
}

/// The timed-text fill a client's `response_format` asks for, when the adapter offers it.
pub(crate) fn timed_text(asked: Option<&str>, offered: &[ResponseFill]) -> Option<ResponseFill> {
    let fill = match asked? {
        "text" => ResponseFill::Text,
        "srt" => ResponseFill::Srt,
        "vtt" => ResponseFill::Vtt,
        "verbose_json" => ResponseFill::VerboseJson,
        _ => return None,
    };
    offered.contains(&fill).then_some(fill)
}

/// One segment as the engine stated it.
struct Segment {
    start: f64,
    end: f64,
    /// The text, read.
    text: String,
    /// The three as they were written.
    written: (String, String, String),
}

/// Builds `fill` from `answer`, the engine's JSON answer after its map. `UPSTREAM_INVALID`: the
/// answer cannot fill it — no text, or segments asked of an answer that has none.
pub(crate) fn build(fill: ResponseFill, answer: &Node) -> Result<Filled, RefusalReason> {
    let invalid = RefusalReason::UpstreamInvalid;
    let text = answer.member(shape::TEXT).ok_or(invalid)?;
    match fill {
        ResponseFill::Text => Ok(Filled {
            content_type: shape::TEXT_PLAIN,
            body: text.as_text().ok_or(invalid)?.trim().as_bytes().to_vec(),
        }),
        ResponseFill::Srt => {
            let mut out = String::new();
            for (at, segment) in segments(answer)?.iter().enumerate() {
                let _ = write!(
                    out,
                    "{}\n{} --> {}\n{}\n\n",
                    at + 1,
                    clock(segment.start, ','),
                    clock(segment.end, ','),
                    segment.text.trim()
                );
            }
            Ok(Filled {
                content_type: shape::SRT,
                body: out.into_bytes(),
            })
        }
        ResponseFill::Vtt => {
            let mut out = "WEBVTT\n\n".to_owned();
            for segment in segments(answer)? {
                let _ = write!(
                    out,
                    "{} --> {}\n{}\n\n",
                    clock(segment.start, '.'),
                    clock(segment.end, '.'),
                    segment.text.trim()
                );
            }
            Ok(Filled {
                content_type: shape::VTT,
                body: out.into_bytes(),
            })
        }
        ResponseFill::VerboseJson => {
            // The engine's text and segments, and the two members it may have stated: nothing
            // else, and no figure it did not state.
            let mut out = String::from("{");
            for name in [shape::LANGUAGE, shape::DURATION] {
                if let Some(value) = answer.member(name) {
                    let _ = write!(out, "\"{name}\":{},", value.text());
                }
            }
            let _ = write!(
                out,
                "\"{}\":{},\"{}\":[",
                shape::TEXT,
                text.text(),
                shape::SEGMENTS
            );
            for (at, segment) in segments(answer)?.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                let (start, end, said) = &segment.written;
                let _ = write!(
                    out,
                    "{{\"{}\":{at},\"{}\":{start},\"{}\":{end},\"{}\":{said}}}",
                    shape::ID,
                    shape::START,
                    shape::END,
                    shape::TEXT
                );
            }
            out.push_str("]}");
            Ok(Filled {
                content_type: shape::JSON,
                body: out.into_bytes(),
            })
        }
        // An image's bytes are filled by `image_as_b64_json`; `usage` is the map's.
        ResponseFill::B64Json | ResponseFill::Usage => Err(invalid),
    }
}

/// The segments of `answer`, each with a start, an end and a text.
fn segments(answer: &Node) -> Result<Vec<Segment>, RefusalReason> {
    let invalid = RefusalReason::UpstreamInvalid;
    let items = answer
        .member(shape::SEGMENTS)
        .and_then(Node::items)
        .ok_or(invalid)?;
    items
        .iter()
        .map(|item| {
            let start = item.member(shape::START).ok_or(invalid)?;
            let end = item.member(shape::END).ok_or(invalid)?;
            let text = item.member(shape::TEXT).ok_or(invalid)?;
            let (from, to) = (
                start.as_number().ok_or(invalid)?,
                end.as_number().ok_or(invalid)?,
            );
            if !(from.is_finite() && to.is_finite() && from >= 0.0 && to >= from) {
                return Err(invalid);
            }
            Ok(Segment {
                start: from,
                end: to,
                text: text.as_text().ok_or(invalid)?,
                written: (start.text(), end.text(), text.text()),
            })
        })
        .collect()
}

/// A time in seconds as `HH:MM:SS` and milliseconds after `separator`, rounded to the nearest
/// millisecond.
fn clock(seconds: f64, separator: char) -> String {
    // A time is not negative and is far below what a u64 of milliseconds holds.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let millis = (seconds * 1000.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}{separator}{:03}",
        millis / 3_600_000,
        millis / 60_000 % 60,
        millis / 1000 % 60,
        millis % 1000
    )
}

/// An image the engine answered with as its own bytes, as the public shape's `data[]` with
/// `b64_json`. `created` is when Fire built the answer, in seconds since 1970, as clients of
/// this shape expect.
pub(crate) fn image_as_b64_json(image: &[u8], created: i64) -> Filled {
    let body = format!(
        "{{\"{}\":{created},\"{}\":[{{\"{}\":\"{}\"}}]}}",
        shape::CREATED,
        shape::DATA,
        shape::B64_JSON,
        base64(image)
    );
    Filled {
        content_type: shape::JSON,
        body: body.into_bytes(),
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rewrite;

    const ANSWER: &[u8] = br#"{"text":" one two three","language":"en","segments":[{"start":0.0,"end":0.5,"text":" one"},{"start":0.5,"end":1.25,"text":"two"},{"start":1.25,"end":3725.5,"text":"three "}],"usage":{"seconds":4}}"#;

    fn filled(fill: ResponseFill) -> String {
        let answer = rewrite::parse(ANSWER).unwrap();
        String::from_utf8(build(fill, &answer).unwrap().body).unwrap()
    }

    #[test]
    fn timed_text_matches_its_golden_files() {
        let golden = |name: &str| {
            std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/golden")
                    .join(name),
            )
            .unwrap()
            .replace("\r\n", "\n")
        };
        assert_eq!(filled(ResponseFill::Text), golden("transcription.txt"));
        assert_eq!(filled(ResponseFill::Srt), golden("transcription.srt"));
        assert_eq!(filled(ResponseFill::Vtt), golden("transcription.vtt"));
        assert_eq!(
            filled(ResponseFill::VerboseJson),
            golden("transcription.json")
        );
    }

    #[test]
    fn segments_asked_of_an_answer_that_has_none_is_upstream_invalid() {
        let answer = rewrite::parse(br#"{"text":"one"}"#).unwrap();
        assert_eq!(
            build(ResponseFill::Srt, &answer),
            Err(RefusalReason::UpstreamInvalid)
        );
        assert!(build(ResponseFill::Text, &answer).is_ok());
        for bad in [
            &br#"{"segments":[]}"#[..],
            br#"{"text":"x","segments":[{"start":"0","end":1,"text":"x"}]}"#,
            br#"{"text":"x","segments":[{"start":2,"end":1,"text":"x"}]}"#,
            br#"{"text":"x","segments":{}}"#,
        ] {
            let answer = rewrite::parse(bad).unwrap();
            assert_eq!(
                build(ResponseFill::Vtt, &answer),
                Err(RefusalReason::UpstreamInvalid),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
    }

    #[test]
    fn a_format_is_filled_only_where_it_is_asked_and_offered() {
        let offered = [ResponseFill::Srt, ResponseFill::Vtt];
        assert_eq!(timed_text(Some("srt"), &offered), Some(ResponseFill::Srt));
        assert_eq!(timed_text(Some("text"), &offered), None);
        assert_eq!(timed_text(Some("json"), &offered), None);
        assert_eq!(timed_text(None, &offered), None);
    }

    #[test]
    fn image_bytes_become_b64_json() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        let filled = image_as_b64_json(b"\x89PNG", 1_700_000_000);
        assert_eq!(filled.content_type, "application/json");
        assert_eq!(
            String::from_utf8(filled.body).unwrap(),
            r#"{"created":1700000000,"data":[{"b64_json":"iVBORw=="}]}"#
        );
    }

    #[test]
    fn usage_is_never_counted() {
        // A fill writes no `usage`: what the engine stated is where its map put it.
        assert!(!filled(ResponseFill::VerboseJson).contains("usage"));
        assert!(!filled(ResponseFill::Srt).contains("usage"));
    }
}
