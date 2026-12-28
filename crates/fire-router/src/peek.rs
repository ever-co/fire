// SPDX-License-Identifier: Apache-2.0
//! Reading three fields from a copy of a request's body (spec F11, D-F11-14, D-F11-40).
//!
//! Fire reads `model`, to route, `stream`, to know how the answer will come, and
//! `response_format`, which an image route refuses one value of. It reads them from a
//! borrowed slice, with a bound on nesting, and keeps nothing else: what is sent to the engine
//! is the client's bytes, and no part of this module ever writes a body.

use fire_types::endpoint::RefusalReason;
use serde::Deserialize;
use serde_json::Value;

/// What was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Peeked {
    /// The model the request names.
    pub(crate) model: String,
    /// Whether the request asks for its answer as a stream.
    pub(crate) stream: bool,
    /// The format the answer is asked in, where the request names one as text.
    pub(crate) response_format: Option<String>,
}

/// The three members, and nothing else of the object: every other member is skipped as it is
/// read and never held.
#[derive(Deserialize)]
struct Three {
    #[serde(default)]
    model: Option<Value>,
    #[serde(default)]
    stream: Option<Value>,
    #[serde(default)]
    response_format: Option<Value>,
}

/// The UTF-8 byte order mark.
const BYTE_ORDER_MARK: &[u8] = b"\xEF\xBB\xBF";

/// `body` without one leading UTF-8 byte order mark (spec F12, D-F12-94).
///
/// RFC 8259 §8.1 lets a parser ignore one, and Windows PowerShell puts one before the text it
/// pipes into another program, whatever `$OutputEncoding` says. Only one, only leading, only
/// UTF-8's: a JSON text exchanged between systems is UTF-8, so a second mark, or UTF-16's, is
/// still not JSON.
pub fn without_byte_order_mark(body: &[u8]) -> &[u8] {
    body.strip_prefix(BYTE_ORDER_MARK).unwrap_or(body)
}

/// Reads `model` and `stream` from `body`. The error is the reason and the field it is
/// about, if it is about one.
pub(crate) fn peek(
    body: &[u8],
    depth: usize,
) -> Result<Peeked, (RefusalReason, Option<&'static str>)> {
    let not_json = (RefusalReason::BodyNotJson, None);
    // An object, and nothing else: a list would be read as the two members in order.
    if body.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return Err(not_json);
    }
    if deepest(body) > depth {
        return Err(not_json);
    }
    let three: Three = serde_json::from_slice(body).map_err(|_| not_json)?;
    let model = match three.model {
        Some(Value::String(model)) if !model.is_empty() => model,
        _ => return Err((RefusalReason::ModelMissing, Some("model"))),
    };
    Ok(Peeked {
        model,
        stream: three.stream == Some(Value::Bool(true)),
        // A format named as an object (a chat request's schema) is not one an image route
        // refuses; only a word is read.
        response_format: match three.response_format {
            Some(Value::String(format)) => Some(format),
            _ => None,
        },
    })
}

/// How deep the nesting of objects and lists in `body` goes, strings left out.
fn deepest(body: &[u8]) -> usize {
    let (mut depth, mut deepest) = (0_usize, 0_usize);
    let (mut in_string, mut escaped) = (false, false);
    for byte in body {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_and_stream_are_read_and_nothing_else() {
        let body = br#"{ "messages": [{"role":"user","content":"a {brace} and a \" quote"}],
                         "model": "model.one", "stream": true, "temperature": 0.10000000000000000555 }"#;
        assert_eq!(
            peek(body, 64),
            Ok(Peeked {
                model: "model.one".to_owned(),
                stream: true,
                response_format: None,
            })
        );
        // `stream` absent, false, or not a boolean is "not a stream".
        for stream in [
            "",
            r#","stream":false"#,
            r#","stream":"yes""#,
            r#","stream":1"#,
        ] {
            let body = format!(r#"{{"model":"m"{stream}}}"#);
            assert!(!peek(body.as_bytes(), 64).unwrap().stream, "{body}");
        }
    }

    #[test]
    fn a_body_that_is_not_an_object_is_refused() {
        for body in [
            &b""[..],
            b"   ",
            b"[\"model.one\", true]",
            b"\"model.one\"",
            b"{\"model\": \"m\"",
            b"{\"model\": \"m\"} trailing",
            b"not json",
        ] {
            assert_eq!(
                peek(body, 64),
                Err((RefusalReason::BodyNotJson, None)),
                "{:?}",
                String::from_utf8_lossy(body)
            );
        }
    }

    #[test]
    fn a_body_that_names_no_model_says_which_field() {
        for body in [
            &br"{}"[..],
            br#"{"stream":true}"#,
            br#"{"model":""}"#,
            br#"{"model":null}"#,
            br#"{"model":7}"#,
            br#"{"model":["m"]}"#,
        ] {
            assert_eq!(
                peek(body, 64),
                Err((RefusalReason::ModelMissing, Some("model"))),
                "{:?}",
                String::from_utf8_lossy(body)
            );
        }
    }

    /// Spec F12 A-F12-48: the bytes Windows PowerShell pipes — a byte order mark, the text and a
    /// carriage return and line feed — are read as the text alone is.
    #[test]
    fn one_leading_byte_order_mark_is_skipped_and_nothing_more() {
        let text = br#"{"model":"model.one","messages":[{"role":"user","content":"hi"}]}"#;
        let piped = [&b"\xEF\xBB\xBF"[..], text, b"\r\n"].concat();
        let body = without_byte_order_mark(&piped);
        assert_eq!(body, [&text[..], b"\r\n"].concat());
        assert_eq!(peek(body, 64), peek(text, 64));
        assert!(peek(body, 64).is_ok());
        // Without one, the body is as it came.
        assert_eq!(without_byte_order_mark(text), text);
        // Two marks, and UTF-16's, are not one UTF-8 mark: still not JSON.
        for refused in [
            [&b"\xEF\xBB\xBF\xEF\xBB\xBF"[..], text].concat(),
            [&b"\xFF\xFE"[..], text].concat(),
            [&b"\xFE\xFF"[..], text].concat(),
        ] {
            assert_eq!(
                peek(without_byte_order_mark(&refused), 64),
                Err((RefusalReason::BodyNotJson, None))
            );
        }
    }

    #[test]
    fn nesting_past_the_bound_is_refused() {
        let nested = |levels: usize| {
            format!(
                r#"{{"model":"m","x":{}{}}}"#,
                "[".repeat(levels),
                "]".repeat(levels)
            )
        };
        // The object itself is one level.
        assert!(peek(nested(7).as_bytes(), 8).is_ok());
        assert_eq!(
            peek(nested(8).as_bytes(), 8),
            Err((RefusalReason::BodyNotJson, None))
        );
        // A bracket inside a string is text.
        let text = format!(r#"{{"model":"m","x":"{}"}}"#, "[".repeat(100));
        assert!(peek(text.as_bytes(), 8).is_ok());
    }
}
