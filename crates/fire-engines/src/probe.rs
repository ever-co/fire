// SPDX-License-Identifier: Apache-2.0
//! Asking a `ready` or `proof` probe (spec F10, D-F10-15): one request to the engine on the
//! loopback address, with the secret where the definition takes one, and the comparison of
//! its answer with what the definition expects.
//!
//! Nothing here knows what a probe asks: the method, the path, the body and the expectation
//! are the definition's. A connection that is refused, an answer that does not come in time
//! and an answer that is not the expected one are all the same thing to a start that waits:
//! "not yet".

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fire_net::loopback::{self, BodyRead, LoopbackLimits, LoopbackMethod, LoopbackRequest};
use fire_types::recipe::{
    BodyExpect, Bound, HttpExpect, HttpMethod, JsonEq, Value, Written, holds_a_word,
};
use fire_types::service::ServiceProbe;
use serde_json::Value as Json;

/// The body a probe or a check sends: its bytes, and the media type they are sent as.
/// Empty: the request has no body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestBody {
    /// The media type. `None`: the request has no body.
    pub content_type: Option<String>,
    /// The bytes.
    pub bytes: Vec<u8>,
}

impl RequestBody {
    /// A file of the release: the releases carry JSON.
    pub fn json(bytes: Vec<u8>) -> Self {
        Self {
            content_type: (!bytes.is_empty()).then(|| "application/json".to_owned()),
            bytes,
        }
    }
}

/// One part of a form a probe or a check sends (spec F10, D-F10-97; F04, D-F04-152).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormValue {
    /// A value written out, or the text of a file of the release (D-F10-107): sent as a plain
    /// field, its bytes as they are.
    Text(String),
    /// A file: the bytes of an artifact shipped in the release, named by its pin's id.
    File {
        /// The name the part gives the file.
        name: String,
        /// Its bytes.
        bytes: Vec<u8>,
    },
}

impl FormValue {
    /// A written value as the text a form carries: a number with every digit it was written
    /// with, a boolean as `true` or `false`.
    pub fn written(value: &Written) -> Self {
        Self::Text(match value {
            Written::Bool(value) => value.to_string(),
            Written::Number(number) => number.to_string(),
            Written::Text(text) => text.clone(),
        })
    }
}

/// The character a form's delimiter is two of (RFC 2046 §5.1.1): written as a character, so that
/// no string of these sources reads as a program's option.
const DASH: char = '-';

/// A `multipart/form-data` body of `parts`, in their order, under a boundary drawn now that
/// no part holds (RFC 7578): the media type, with the boundary, and the bytes.
pub fn form(parts: &[(String, FormValue)]) -> RequestBody {
    let boundary = loop {
        let mut bits = [0_u8; 16];
        // A boundary only has to be absent from the parts; without the system's random bits a
        // fixed one is tried, and refused below like any other that a part holds.
        let _ = getrandom::fill(&mut bits);
        let text = bits.iter().fold(String::new(), |mut text, byte| {
            use std::fmt::Write as _;
            let _ = write!(text, "{byte:02x}");
            text
        });
        let boundary = format!("fire-form-{text}");
        let inside = parts.iter().any(|(_, value)| match value {
            FormValue::Text(text) => text.contains(&boundary),
            FormValue::File { bytes, .. } => bytes
                .windows(boundary.len())
                .any(|window| window == boundary.as_bytes()),
        });
        if !inside {
            break boundary;
        }
    };
    let mut bytes = Vec::new();
    for (name, value) in parts {
        bytes.extend_from_slice(format!("{DASH}{DASH}{boundary}\r\n").as_bytes());
        match value {
            FormValue::Text(text) => {
                bytes.extend_from_slice(
                    format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
                );
                bytes.extend_from_slice(text.as_bytes());
            }
            FormValue::File {
                name: file,
                bytes: content,
            } => {
                bytes.extend_from_slice(
                    format!(
                        "Content-Disposition: form-data; name=\"{name}\"; filename=\"{file}\"\r\n\
                         Content-Type: application/octet-stream\r\n\r\n"
                    )
                    .as_bytes(),
                );
                bytes.extend_from_slice(content);
            }
        }
        bytes.extend_from_slice(b"\r\n");
    }
    bytes.extend_from_slice(format!("{DASH}{DASH}{boundary}{DASH}{DASH}\r\n").as_bytes());
    RequestBody {
        content_type: Some(format!("multipart/form-data; boundary={boundary}")),
        bytes,
    }
}

/// What an answer that is not read as JSON turned out to be: its status, its media type and how
/// much of it arrived, read no further than the least length asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerSeen {
    /// The status.
    pub status: u16,
    /// The media type the engine stated. `None`: it stated none.
    pub content_type: Option<String>,
    /// How many bytes of the body arrived, up to the least length asked for.
    pub bytes: u64,
}

/// Why an answer was not seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotSeen {
    /// The connection could not be made, or the answer did not come in time.
    NoAnswer,
    /// `cancel` was set.
    Cancelled,
}

/// Sends `request` with `body` and reads the answer's head and at most `enough` bytes of its body
/// (spec F10, D-F10-97): an answer that is audio or an image is compared by its media type and
/// its length, never read whole.
pub fn ask_for_body(
    port: u16,
    (request, body): (&LoopbackRequest<'_>, &RequestBody),
    limits: &LoopbackLimits,
    enough: u64,
    cancel: Option<&AtomicBool>,
) -> Result<AnswerSeen, NotSeen> {
    let deadline = Instant::now() + limits.total;
    let left = || deadline.saturating_duration_since(Instant::now());
    let cancelled = || cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed));
    let asked = LoopbackRequest {
        content_type: body.content_type.as_deref(),
        body: &body.bytes,
        ..*request
    };
    let mut exchange =
        loopback::begin(port, &asked, limits.connect, left()).map_err(|_| NotSeen::NoAnswer)?;
    let head = loop {
        if cancelled() {
            return Err(NotSeen::Cancelled);
        }
        if left().is_zero() {
            return Err(NotSeen::NoAnswer);
        }
        match exchange.head(left().min(Duration::from_millis(250))) {
            Ok(Some(head)) => break head,
            Ok(None) => {}
            Err(_) => return Err(NotSeen::NoAnswer),
        }
    };
    let mut seen = 0_u64;
    let mut buffer = vec![0_u8; 64 * 1024];
    while seen < enough {
        if cancelled() {
            return Err(NotSeen::Cancelled);
        }
        if left().is_zero() {
            return Err(NotSeen::NoAnswer);
        }
        match exchange.read(&mut buffer, left().min(Duration::from_millis(250))) {
            Ok(BodyRead::Bytes(read)) => seen = seen.saturating_add(read as u64),
            // The body ended, or broke off: what arrived is what is compared.
            Ok(BodyRead::End) | Err(_) => break,
            Ok(BodyRead::NotYet) => {}
        }
    }
    Ok(AnswerSeen {
        status: head.status,
        content_type: head.content_type,
        bytes: seen,
    })
}

/// Whether an answer that is not JSON is what `body` expects: the media type's type and
/// subtype, compared without regard to case and without its parameters, and at least the least
/// length (spec F10, D-F10-97).
pub fn body_holds(body: &BodyExpect, seen: &AnswerSeen) -> bool {
    let media = |text: &str| {
        text.split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
    };
    seen.content_type
        .as_deref()
        .is_some_and(|stated| media(stated) == media(&body.content_type))
        && seen.bytes >= body.min_bytes
}

/// Whether an expectation can be compared as it stands: it holds no parameter of a recipe.
/// A registered instance's probes are resolved, so one that still names a parameter cannot be
/// asked and is refused at `register`.
pub(crate) fn is_resolved(expect: &HttpExpect) -> bool {
    expect.json.as_ref().is_none_or(|json| {
        !matches!(json.eq, Some(JsonEq::Value(Value::Ref(_))))
            && !matches!(json.gte, Some(Bound::Param(_)))
            && !matches!(json.lte, Some(Bound::Param(_)))
    })
}

/// Asks `probe` once. `true`: the answer is the one the definition expects.
pub(crate) fn ask(
    port: u16,
    probe: &ServiceProbe,
    bearer: Option<&str>,
    body: &RequestBody,
    (connect, total): (Duration, Duration),
    body_bytes: usize,
) -> bool {
    let request = LoopbackRequest {
        method: match probe.http.method {
            HttpMethod::Get => LoopbackMethod::Get,
            HttpMethod::Head => LoopbackMethod::Head,
            HttpMethod::Post => LoopbackMethod::Post,
        },
        path: &probe.http.path,
        bearer,
        content_type: body.content_type.as_deref(),
        accept: None,
        body: &body.bytes,
    };
    let limits = LoopbackLimits {
        connect,
        total,
        body_bytes,
    };
    // An answer that is not JSON — audio, an image — is compared by its media type and its
    // length, read no further than that (D-F10-97).
    if let Some(expected) = &probe.expect.body {
        return ask_for_body(port, (&request, body), &limits, expected.min_bytes, None)
            .is_ok_and(|seen| seen.status == probe.expect.status && body_holds(expected, &seen));
    }
    loopback::ask(port, &request, &limits)
        .is_ok_and(|answer| holds(&probe.expect, answer.status, &answer.body))
}

/// Whether an answer is what a definition expects: the status, and one member of the body.
pub fn holds(expect: &HttpExpect, status: u16, body: &[u8]) -> bool {
    if status != expect.status {
        return false;
    }
    let Some(test) = &expect.json else {
        return true;
    };
    let Ok(answer) = serde_json::from_slice::<Json>(body) else {
        return false;
    };
    let found = member(&answer, &test.path);
    if test.contains_any.is_empty() && found.is_none() {
        return false;
    }
    let found = found.unwrap_or(&Json::Null);
    if test.non_empty.is_some() && is_empty(found) {
        return false;
    }
    if let Some(expected) = &test.eq
        && !equals(found, expected)
    {
        return false;
    }
    let number = |bound: &Bound| match bound {
        Bound::Number(number) => number.as_f64(),
        Bound::Param(_) => None,
    };
    if let Some(least) = &test.gte
        && !number(least)
            .zip(found.as_f64())
            .is_some_and(|(least, found)| found >= least)
    {
        return false;
    }
    if let Some(most) = &test.lte
        && !number(most)
            .zip(found.as_f64())
            .is_some_and(|(most, found)| found <= most)
    {
        return false;
    }
    // A word in the member or in one read with it (spec F04, D-F04-118): the same comparison
    // a run's check makes.
    if !test.contains_any.is_empty() {
        return std::iter::once(&test.path)
            .chain(&test.or_paths)
            .filter_map(|path| member(&answer, path))
            .filter_map(Json::as_str)
            .any(|text| holds_a_word(text, &test.contains_any));
    }
    true
}

/// The member of `answer` at a dotted path with optional array positions: `a.b[0].c`, or
/// `a.b.0.c`.
fn member<'a>(answer: &'a Json, path: &str) -> Option<&'a Json> {
    let mut found = answer;
    for part in path.split('.') {
        let (name, positions) = part.split_once('[').unwrap_or((part, ""));
        if !name.is_empty() {
            found = match found {
                Json::Array(items) => items.get(name.parse::<usize>().ok()?)?,
                other => other.get(name)?,
            };
        }
        for position in positions.split('[').filter(|position| !position.is_empty()) {
            found = found.get(position.strip_suffix(']')?.parse::<usize>().ok()?)?;
        }
    }
    Some(found)
}

fn is_empty(found: &Json) -> bool {
    match found {
        Json::Null => true,
        Json::String(text) => text.is_empty(),
        Json::Array(items) => items.is_empty(),
        Json::Object(members) => members.is_empty(),
        Json::Bool(_) | Json::Number(_) => false,
    }
}

fn equals(found: &Json, expected: &JsonEq) -> bool {
    match expected {
        JsonEq::Bool(expected) => found.as_bool() == Some(*expected),
        JsonEq::Number(expected) => found
            .as_f64()
            .zip(expected.as_f64())
            .is_some_and(|(found, expected)| (found - expected).abs() < f64::EPSILON),
        JsonEq::Value(Value::Literal(expected)) => found.as_str() == Some(expected.as_str()),
        // Unresolved: refused at `register`, and never equal to anything here.
        JsonEq::Value(Value::Ref(_)) => false,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn expect(value: serde_json::Value) -> HttpExpect {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn the_status_is_compared_first_and_a_body_only_when_asked() {
        let plain = expect(json!({ "status": 200 }));
        assert!(holds(&plain, 200, b"not json at all"));
        assert!(!holds(&plain, 503, b""));
    }

    #[test]
    fn one_member_of_the_answer_is_compared() {
        let body =
            br#"{"ready":true,"slots":[{"id":7,"name":""}],"usage":{"tokens":3},"model":"one"}"#;
        for (test, holds_it) in [
            (json!({ "path": "ready", "eq": true }), true),
            (json!({ "path": "ready", "eq": false }), false),
            (json!({ "path": "slots[0].id", "eq": 7 }), true),
            (json!({ "path": "slots.0.id", "gte": 7 }), true),
            (json!({ "path": "slots[0].id", "lte": 6 }), false),
            (json!({ "path": "slots[1].id", "gte": 0 }), false),
            (json!({ "path": "usage.tokens", "gte": 1 }), true),
            (json!({ "path": "model", "eq": "one" }), true),
            (json!({ "path": "model", "eq": "two" }), false),
            (json!({ "path": "model", "non_empty": true }), true),
            (json!({ "path": "slots[0].name", "non_empty": true }), false),
            (json!({ "path": "absent", "non_empty": true }), false),
        ] {
            let expected = expect(json!({ "status": 200, "json": test.clone() }));
            assert_eq!(holds(&expected, 200, body), holds_it, "{test}");
        }
    }

    /// D-F10-97: a form holds each part by its name, a file with its bytes untouched, and a
    /// boundary that no part holds.
    #[test]
    fn a_form_holds_each_part_whole_under_a_boundary_no_part_holds() {
        let wav = b"RIFF\x00\x01binary\r\n--not-a-boundary".to_vec();
        let body = form(&[
            (
                "file".to_owned(),
                FormValue::File {
                    name: "bench-input.speech".to_owned(),
                    bytes: wav.clone(),
                },
            ),
            (
                "response_format".to_owned(),
                FormValue::written(&Written::Text("json".to_owned())),
            ),
            (
                "temperature".to_owned(),
                FormValue::written(&Written::Number(serde_json::Number::from(0))),
            ),
        ]);
        let kind = body.content_type.unwrap();
        let boundary = kind
            .strip_prefix("multipart/form-data; boundary=")
            .unwrap()
            .to_owned();
        assert!(boundary.starts_with("fire-form-") && boundary.len() == 42);
        let text = String::from_utf8_lossy(&body.bytes);
        assert!(text.starts_with(&format!("--{boundary}\r\n")));
        assert!(text.ends_with(&format!("--{boundary}--\r\n")));
        assert!(text.contains(
            "name=\"file\"; filename=\"bench-input.speech\"\r\nContent-Type: application/octet-stream"
        ));
        assert!(text.contains("name=\"response_format\"\r\n\r\njson\r\n"));
        assert!(text.contains("name=\"temperature\"\r\n\r\n0\r\n"));
        // The file's bytes are there whole, as they were.
        assert!(body.bytes.windows(wav.len()).any(|window| window == wav));
        assert_eq!(text.matches(&format!("--{boundary}\r\n")).count(), 3);
    }

    /// D-F10-97: an answer that is not JSON holds when its media type is the one expected,
    /// whatever its parameters and case, and it is at least the least length.
    #[test]
    fn an_answer_that_is_not_json_is_compared_by_its_type_and_length() {
        let expected = BodyExpect {
            content_type: "audio/wav".to_owned(),
            min_bytes: 1000,
        };
        let seen = |kind: Option<&str>, bytes: u64| AnswerSeen {
            status: 200,
            content_type: kind.map(str::to_owned),
            bytes,
        };
        assert!(body_holds(&expected, &seen(Some("audio/wav"), 1000)));
        assert!(body_holds(
            &expected,
            &seen(Some("Audio/WAV; rate=16000"), 4096)
        ));
        assert!(!body_holds(&expected, &seen(Some("audio/wav"), 999)));
        assert!(!body_holds(&expected, &seen(Some("audio/mpeg"), 4096)));
        assert!(!body_holds(
            &expected,
            &seen(Some("application/json"), 4096)
        ));
        assert!(!body_holds(&expected, &seen(None, 4096)));
    }

    #[test]
    fn an_expectation_that_still_names_a_parameter_is_not_resolved() {
        assert!(is_resolved(&expect(json!({ "status": 200 }))));
        assert!(is_resolved(&expect(
            json!({ "status": 200, "json": { "path": "a", "gte": 1 } })
        )));
        for test in [
            json!({ "path": "a", "gte": "{context}" }),
            json!({ "path": "a", "eq": "{sequences}" }),
        ] {
            let unresolved = expect(json!({ "status": 200, "json": test }));
            assert!(!is_resolved(&unresolved));
            assert!(!holds(&unresolved, 200, br#"{"a":1}"#));
        }
    }
}
