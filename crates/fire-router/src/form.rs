// SPDX-License-Identifier: Apache-2.0
//! Reading a `multipart/form-data` body inside its bounds (spec F11, D-F11-40, D-F11-41,
//! D-F11-81, D-F11-82).
//!
//! A form is read for where its parts are, and for the content of three named fields —
//! `model`, `stream` and `response_format` — and nothing else. A file part's content is never
//! parsed: its place is kept, so that a media helper the adapter names can convert it, and the
//! engine is otherwise sent the client's bytes. Every bound is checked as the form is walked,
//! before anything is kept: the number of parts, the length of a part's headers, the length of
//! a named field.

use std::ops::Range;

use fire_types::endpoint::RefusalReason;

use crate::shape;

/// The most characters a boundary has (RFC 2046 §5.1.1).
const BOUNDARY_MOST: usize = 70;

/// The bounds a form is read inside (spec F11, D-F11-59).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FormBounds {
    /// The most parts a form has.
    pub(crate) parts: usize,
    /// The most bytes of one part's headers.
    pub(crate) part_header_bytes: usize,
    /// The most bytes of a named field's content.
    pub(crate) field_bytes: usize,
}

/// One part of a form: where it is in the body, and what its headers say of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Part {
    /// The part's `name`.
    pub(crate) name: String,
    /// Whether the part names a file.
    pub(crate) file: bool,
    /// The whole part, headers and content, in the body.
    pub(crate) whole: Range<usize>,
    /// Its content, in the body.
    pub(crate) content: Range<usize>,
}

/// What was read of a form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Form {
    /// Its parts, in their order.
    pub(crate) parts: Vec<Part>,
    /// The field `model`. `None`: the form has none.
    pub(crate) model: Option<String>,
    /// Whether the field `stream` says `true`.
    pub(crate) stream: bool,
    /// The field `response_format`. `None`: the form has none.
    pub(crate) response_format: Option<String>,
}

/// The boundary of a form, from the request's declared media type.
///
/// `Err(MediaTypeNotAllowed)`: the type is not `multipart/form-data`, or it states no boundary.
/// `Err(MultipartInvalid)`: it states one the standard does not allow — empty, longer than
/// seventy characters, or of a character a boundary cannot hold. Both are judged from the
/// header, before a byte of the body is read.
pub fn boundary(content_type: Option<&str>) -> Result<String, RefusalReason> {
    let not_a_form = RefusalReason::MediaTypeNotAllowed;
    let mut pieces = content_type.ok_or(not_a_form)?.split(';');
    let kind = pieces.next().unwrap_or_default().trim();
    if !kind.eq_ignore_ascii_case("multipart/form-data") {
        return Err(not_a_form);
    }
    let mut found = None;
    for piece in pieces {
        let Some((name, value)) = piece.split_once('=') else {
            continue;
        };
        if name.trim().eq_ignore_ascii_case("boundary") {
            if found.is_some() {
                // Two boundaries: which one the client meant cannot be told.
                return Err(RefusalReason::MultipartInvalid);
            }
            found = Some(value.trim());
        }
    }
    let value = found.ok_or(not_a_form)?;
    let value = match value.strip_prefix('"') {
        Some(quoted) => quoted
            .strip_suffix('"')
            .ok_or(RefusalReason::MultipartInvalid)?,
        None => value,
    };
    let allowed = |c: char| c.is_ascii_alphanumeric() || "'()+_,-./:=? ".contains(c);
    if value.is_empty()
        || value.len() > BOUNDARY_MOST
        || value.ends_with(' ')
        || !value.chars().all(allowed)
    {
        return Err(RefusalReason::MultipartInvalid);
    }
    Ok(value.to_owned())
}

/// Reads `body`, a form whose boundary is `boundary`, inside `bounds`.
pub(crate) fn read(body: &[u8], boundary: &str, bounds: FormBounds) -> Result<Form, RefusalReason> {
    let invalid = RefusalReason::MultipartInvalid;
    let dash = [b"--", boundary.as_bytes()].concat();
    let delimiter = [b"\r\n", dash.as_slice()].concat();
    let finder = Finder::new(&delimiter);

    // The first boundary: at the very start, or after a preamble and a line end.
    let mut at = if body.starts_with(&dash) {
        dash.len()
    } else {
        finder.find(body, 0).ok_or(invalid)? + delimiter.len()
    };
    let mut form = Form {
        parts: Vec::new(),
        model: None,
        stream: false,
        response_format: None,
    };
    let mut named = [false; 3];
    loop {
        // After a boundary: `--` closes the form; else padding and a line end open a part.
        if body.get(at..at + 2) == Some(b"--") {
            break;
        }
        while matches!(body.get(at), Some(b' ' | b'\t')) {
            at += 1;
        }
        if body.get(at..at + 2) != Some(b"\r\n") {
            return Err(invalid);
        }
        let start = at + 2;
        // The part ends where the next delimiter begins; a form without one is not closed.
        let end = finder.find(body, start).ok_or(invalid)?;
        if form.parts.len() == bounds.parts {
            return Err(invalid);
        }
        let part = part(body, start..end, bounds)?;
        let which = shape::FORM_FIELDS
            .iter()
            .position(|field| *field == part.name);
        if let Some(which) = which {
            if named[which] {
                // A field twice: which one the client meant cannot be told.
                return Err(invalid);
            }
            named[which] = true;
            let content = &body[part.content.clone()];
            if content.len() > bounds.field_bytes {
                return Err(invalid);
            }
            let text = std::str::from_utf8(content).map_err(|_| invalid)?;
            match shape::FORM_FIELDS[which] {
                shape::MODEL => form.model = Some(text.to_owned()),
                shape::STREAM => form.stream = text.trim() == "true",
                _ => form.response_format = Some(text.trim().to_owned()),
            }
        }
        form.parts.push(part);
        at = end + delimiter.len();
    }
    Ok(form)
}

/// One part's headers: the length bound, then `Content-Disposition: form-data` and its `name`.
fn part(body: &[u8], whole: Range<usize>, bounds: FormBounds) -> Result<Part, RefusalReason> {
    let invalid = RefusalReason::MultipartInvalid;
    let bytes = &body[whole.clone()];
    // The headers end at the first empty line; a part with none begins with it.
    let (headers, content_at) = if bytes.starts_with(b"\r\n") {
        (&bytes[..0], 2)
    } else {
        let look = &bytes[..bytes.len().min(bounds.part_header_bytes + 4)];
        let end = look
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .ok_or(invalid)?;
        (&bytes[..end], end + 4)
    };
    if headers.len() > bounds.part_header_bytes {
        return Err(invalid);
    }
    let headers = std::str::from_utf8(headers).map_err(|_| invalid)?;
    let mut disposition = None;
    for line in headers.split("\r\n") {
        let (name, value) = line.split_once(':').ok_or(invalid)?;
        if name.trim().eq_ignore_ascii_case("content-disposition") {
            if disposition.is_some() {
                return Err(invalid);
            }
            disposition = Some(value.trim());
        }
    }
    let (name, file) = disposition_of(disposition.ok_or(invalid)?).ok_or(invalid)?;
    Ok(Part {
        name,
        file,
        content: whole.start + content_at..whole.end,
        whole,
    })
}

/// `form-data; name="…"; filename="…"`: the name, and whether a file is named.
fn disposition_of(value: &str) -> Option<(String, bool)> {
    let mut rest = value;
    let kind = take_token(&mut rest);
    if !kind.eq_ignore_ascii_case("form-data") {
        return None;
    }
    let (mut name, mut file) = (None, false);
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        rest = rest.strip_prefix(';')?.trim_start();
        let key = take_token(&mut rest).to_ascii_lowercase();
        rest = rest.trim_start().strip_prefix('=')?.trim_start();
        let value = if let Some(quoted) = rest.strip_prefix('"') {
            let (value, after) = quoted_string(quoted)?;
            rest = after;
            value
        } else {
            take_token(&mut rest).to_owned()
        };
        match key.as_str() {
            "name" if name.is_none() => name = Some(value),
            "name" => return None,
            "filename" | "filename*" => file = true,
            _ => {}
        }
    }
    Some((name?, file))
}

/// The leading token of `rest`, which is moved past it.
fn take_token<'a>(rest: &mut &'a str) -> &'a str {
    let end = rest
        .find(|c: char| c == ';' || c == '=' || c.is_whitespace())
        .unwrap_or(rest.len());
    let (token, after) = rest.split_at(end);
    *rest = after;
    token
}

/// A quoted string's content, with `\` escapes taken off, and what follows its closing quote.
fn quoted_string(text: &str) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut characters = text.char_indices();
    while let Some((at, character)) = characters.next() {
        match character {
            '"' => return Some((value, &text[at + 1..])),
            '\\' => value.push(characters.next()?.1),
            other => value.push(other),
        }
    }
    None
}

/// A form rebuilt with one part's content replaced, every other byte as it came (spec F11,
/// D-F11-46): the same parts in the same order, the replaced part's headers as the client wrote
/// them but for the content type, which says what the content now is.
pub(crate) fn with_part_replaced(
    body: &[u8],
    form: &Form,
    which: usize,
    content_type: &str,
    content: &[u8],
) -> Vec<u8> {
    let part = &form.parts[which];
    let headers = &body[part.whole.start..part.content.start];
    let mut out = Vec::with_capacity(body.len() + content.len());
    out.extend_from_slice(&body[..part.whole.start]);
    // The client's header lines but its content type, then Fire's.
    let text = String::from_utf8_lossy(headers);
    for line in text.split("\r\n").filter(|line| !line.is_empty()) {
        let is_type = line
            .split_once(':')
            .is_some_and(|(name, _)| name.trim().eq_ignore_ascii_case("content-type"));
        if !is_type {
            out.extend_from_slice(line.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
    }
    out.extend_from_slice(b"Content-Type: ");
    out.extend_from_slice(content_type.as_bytes());
    out.extend_from_slice(b"\r\n\r\n");
    out.extend_from_slice(content);
    out.extend_from_slice(&body[part.content.end..]);
    out
}

/// A search for one pattern in linear time, whatever the body holds: a hostile form could
/// otherwise make a naive search compare its whole boundary at every byte.
struct Finder<'a> {
    pattern: &'a [u8],
    /// For each prefix of the pattern, the longest proper prefix that is also its suffix.
    fallback: Vec<usize>,
}

impl<'a> Finder<'a> {
    fn new(pattern: &'a [u8]) -> Self {
        let mut fallback = vec![0; pattern.len()];
        let mut matched = 0;
        for at in 1..pattern.len() {
            while matched > 0 && pattern[at] != pattern[matched] {
                matched = fallback[matched - 1];
            }
            if pattern[at] == pattern[matched] {
                matched += 1;
            }
            fallback[at] = matched;
        }
        Self { pattern, fallback }
    }

    /// Where the pattern next begins in `text`, at or after `from`.
    fn find(&self, text: &[u8], from: usize) -> Option<usize> {
        if self.pattern.is_empty() {
            return Some(from);
        }
        let mut matched = 0;
        for (at, byte) in text.iter().enumerate().skip(from) {
            while matched > 0 && *byte != self.pattern[matched] {
                matched = self.fallback[matched - 1];
            }
            if *byte == self.pattern[matched] {
                matched += 1;
            }
            if matched == self.pattern.len() {
                return Some(at + 1 - matched);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOUNDARY: &str = "----fire-test-7MA4YWxkTrZu0gW";

    fn bounds() -> FormBounds {
        FormBounds {
            parts: 32,
            part_header_bytes: 8 << 10,
            field_bytes: 64 << 10,
        }
    }

    /// A form of `parts`, each a name, an optional file name and its content.
    fn form(parts: &[(&str, Option<&str>, &[u8])]) -> Vec<u8> {
        let mut body = Vec::new();
        for (name, file, content) in parts {
            body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
            match file {
                Some(file) => body.extend_from_slice(
                    format!(
                        "Content-Disposition: form-data; name=\"{name}\"; filename=\"{file}\"\r\n\
                         Content-Type: application/octet-stream\r\n\r\n"
                    )
                    .as_bytes(),
                ),
                None => body.extend_from_slice(
                    format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
                ),
            }
            body.extend_from_slice(content);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
        body
    }

    #[test]
    fn the_model_is_found_after_the_file_part_and_the_file_is_never_parsed() {
        // Bytes that are valid in no format, and that hold what looks like a boundary's start.
        let file: &[u8] = b"\xFF\xFE\x00\r\n--not-the-boundary\r\n\x80";
        let body = form(&[
            ("file", Some("clip.bin"), file),
            ("model", None, b"model.speech"),
            ("response_format", None, b"srt"),
            ("stream", None, b"true"),
        ]);
        let read = read(&body, BOUNDARY, bounds()).unwrap();
        assert_eq!(read.model.as_deref(), Some("model.speech"));
        assert_eq!(read.response_format.as_deref(), Some("srt"));
        assert!(read.stream);
        assert_eq!(read.parts.len(), 4);
        let part = &read.parts[0];
        assert!(part.file);
        assert_eq!(part.name, "file");
        assert_eq!(&body[part.content.clone()], file);
        assert_eq!(&body[part.whole.clone()][..20], b"Content-Disposition:");
    }

    #[test]
    fn a_preamble_an_epilogue_padding_and_a_quoted_name_are_read() {
        let mut body = b"a preamble a reader skips\r\n".to_vec();
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}  \r\nContent-Disposition: form-data; name=\"mo\\\"del\"\r\n\r\nx\r\n\
                 --{BOUNDARY}\r\ncontent-disposition: FORM-DATA; name=model\r\n\r\nm\r\n\
                 --{BOUNDARY}--an epilogue"
            )
            .as_bytes(),
        );
        let read = read(&body, BOUNDARY, bounds()).unwrap();
        assert_eq!(read.parts[0].name, "mo\"del");
        assert_eq!(read.model.as_deref(), Some("m"));
        assert!(!read.stream);
    }

    #[test]
    fn past_each_bound_the_form_is_invalid() {
        let invalid = Err(RefusalReason::MultipartInvalid);
        // Parts.
        let many: Vec<(&str, Option<&str>, &[u8])> =
            (0..3).map(|_| ("x", None, &b"1"[..])).collect();
        let tight = FormBounds {
            parts: 2,
            ..bounds()
        };
        assert_eq!(read(&form(&many), BOUNDARY, tight).map(|_| ()), invalid);
        assert!(read(&form(&many[..2]), BOUNDARY, tight).is_ok());
        // A part's headers.
        let long = "n".repeat(100);
        let body = form(&[(&long, None, b"1")]);
        let tight = FormBounds {
            part_header_bytes: 60,
            ..bounds()
        };
        assert_eq!(read(&body, BOUNDARY, tight).map(|_| ()), invalid);
        assert!(read(&body, BOUNDARY, bounds()).is_ok());
        // A named field; a part that is not one of the three has no such bound.
        let tight = FormBounds {
            field_bytes: 4,
            ..bounds()
        };
        assert_eq!(
            read(&form(&[("model", None, b"model.one")]), BOUNDARY, tight).map(|_| ()),
            invalid
        );
        assert!(
            read(
                &form(&[("file", Some("f"), b"0123456789")]),
                BOUNDARY,
                tight
            )
            .is_ok()
        );
    }

    #[test]
    fn a_form_that_cannot_be_read_is_invalid() {
        let invalid = Err(RefusalReason::MultipartInvalid);
        let good = form(&[("model", None, b"m")]);
        // No closing delimiter, or none at all.
        assert_eq!(
            read(&good[..good.len() - 8], BOUNDARY, bounds()).map(|_| ()),
            invalid
        );
        assert_eq!(read(b"model=m", BOUNDARY, bounds()).map(|_| ()), invalid);
        // A field twice.
        let twice = form(&[("model", None, b"a"), ("model", None, b"b")]);
        assert_eq!(read(&twice, BOUNDARY, bounds()).map(|_| ()), invalid);
        // A part with no disposition, or no name, or a line that is no header.
        for headers in [
            "Content-Type: text/plain",
            "Content-Disposition: form-data",
            "Content-Disposition: attachment; name=\"model\"",
            "not a header",
        ] {
            let body = format!("--{BOUNDARY}\r\n{headers}\r\n\r\nm\r\n--{BOUNDARY}--");
            assert_eq!(
                read(body.as_bytes(), BOUNDARY, bounds()).map(|_| ()),
                invalid,
                "{headers}"
            );
        }
        // The model's field that is not text.
        let body = form(&[("model", None, b"\xFF")]);
        assert_eq!(read(&body, BOUNDARY, bounds()).map(|_| ()), invalid);
    }

    #[test]
    fn the_boundary_is_judged_from_the_header() {
        assert_eq!(
            boundary(Some("multipart/form-data; boundary=abc")).as_deref(),
            Ok("abc")
        );
        assert_eq!(
            boundary(Some(
                "Multipart/Form-Data ; charset=utf-8; BOUNDARY=\"a b'()+_,-./:=?\""
            ))
            .as_deref(),
            Ok("a b'()+_,-./:=?")
        );
        for not_a_form in [
            None,
            Some("application/json"),
            Some("multipart/mixed; boundary=abc"),
            Some("multipart/form-data"),
            Some("multipart/form-data; charset=utf-8"),
        ] {
            assert_eq!(
                boundary(not_a_form),
                Err(RefusalReason::MediaTypeNotAllowed),
                "{not_a_form:?}"
            );
        }
        let long = format!("multipart/form-data; boundary={}", "b".repeat(71));
        for invalid in [
            "multipart/form-data; boundary=",
            "multipart/form-data; boundary=\"\"",
            "multipart/form-data; boundary=\"abc",
            "multipart/form-data; boundary=\"ends with a space \"",
            "multipart/form-data; boundary=a\u{e9}",
            "multipart/form-data; boundary=a; boundary=b",
            long.as_str(),
        ] {
            assert_eq!(
                boundary(Some(invalid)),
                Err(RefusalReason::MultipartInvalid),
                "{invalid}"
            );
        }
        let longest = format!("multipart/form-data; boundary={}", "b".repeat(70));
        assert!(boundary(Some(&longest)).is_ok());
    }

    #[test]
    fn the_boundary_is_found_in_linear_time_whatever_the_body_holds() {
        let finder = Finder::new(b"abcabd");
        assert_eq!(finder.find(b"abcabcabd", 0), Some(3));
        assert_eq!(finder.find(b"abcab", 0), None);
        // A body of near misses: a naive search compares the whole boundary at every byte.
        let boundary = "-".repeat(70);
        let mut body =
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"\r\n\r\n")
                .into_bytes();
        let near: Vec<u8> = [&b"\r\n"[..], &[b'-'; 71][..]].concat();
        while body.len() < 4 << 20 {
            body.extend_from_slice(&near[..near.len() - 2]);
        }
        // Not closed: refused, and refused at once.
        let began = std::time::Instant::now();
        assert_eq!(
            read(&body, &boundary, bounds()).map(|_| ()),
            Err(RefusalReason::MultipartInvalid)
        );
        assert!(began.elapsed() < std::time::Duration::from_secs(5));
    }
}
