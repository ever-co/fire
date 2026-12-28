// SPDX-License-Identifier: Apache-2.0
//! `write_file`: a template of the release, typed values, and nothing to escape (spec F04,
//! D-F04-34).
//!
//! A placeholder is `{name}`; two braces stand for one. A value is rendered as its type says
//! and is then held to a short list of characters: this crate does not escape a value for the
//! file's format, because a guessed escape is how a value becomes a second key. A value that
//! would need escaping is refused instead.

use std::collections::BTreeMap;

use fire_types::ActionCode;
use fire_types::action::ParamValue;

use crate::finding::Finding;

/// The characters a rendered value may hold besides letters and digits.
const PLAIN: &str = " ._-/:~";

/// Whether a rendered value needs no escaping in any format a file may have.
fn is_plain(value: &str) -> bool {
    value
        .chars()
        .all(|found| found.is_alphanumeric() || PLAIN.contains(found))
}

/// A template with every placeholder filled in.
///
/// `place` says what a value is as text: this module knows the shape of a template and the
/// rule about characters, and not where a folder or a stored file is on this machine.
pub(crate) fn render(
    template: &[u8],
    values: &BTreeMap<String, ParamValue>,
    place: &dyn Fn(&ParamValue) -> Result<String, Finding>,
) -> Result<Vec<u8>, Finding> {
    let invalid = |why: &str| Finding::invalid("template", why);
    let text = std::str::from_utf8(template).map_err(|_| invalid("the template is not text"))?;
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if let Some(after) = tail.strip_prefix("{{") {
            out.push('{');
            rest = after;
            continue;
        }
        if let Some(after) = tail.strip_prefix("}}") {
            out.push('}');
            rest = after;
            continue;
        }
        let (name, after) = tail
            .strip_prefix('{')
            .and_then(|inner| inner.split_once('}'))
            .ok_or_else(|| invalid("the template holds a brace that opens no placeholder"))?;
        let value = values
            .get(name)
            .ok_or_else(|| invalid("the template names a value the action does not hold"))?;
        let rendered = place(value)?;
        if !is_plain(&rendered) {
            // The value is not shown: it may be a path of this machine.
            return Err(Finding::new(
                ActionCode::PathRefused,
                format!("values.{name}"),
                "the value holds a character that would need escaping in the file",
            ));
        }
        out.push_str(&rendered);
        rest = after;
    }
    out.push_str(rest);
    Ok(out.into_bytes())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn as_text(value: &ParamValue) -> Result<String, Finding> {
        Ok(match value {
            ParamValue::Enum(text) | ParamValue::FirePath(text) => text.clone(),
            ParamValue::Int(number) => number.to_string(),
            ParamValue::Bool(flag) => flag.to_string(),
            _ => return Err(Finding::invalid("values", "not rendered here")),
        })
    }

    fn values(pairs: &[(&str, ParamValue)]) -> BTreeMap<String, ParamValue> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect()
    }

    #[test]
    fn a_template_is_filled_in_and_two_braces_stand_for_one() {
        let given = values(&[
            ("dir", ParamValue::FirePath("engines/example/b1".to_owned())),
            ("workers", ParamValue::Int(4)),
            ("chatty", ParamValue::Bool(false)),
        ]);
        let rendered = render(
            b"{{ \"dir\": \"{dir}\", \"workers\": {workers}, \"chatty\": {chatty} }}\n",
            &given,
            &as_text,
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(rendered).unwrap(),
            "{ \"dir\": \"engines/example/b1\", \"workers\": 4, \"chatty\": false }\n"
        );
        // A brace that opens nothing, a value nobody gave, and bytes that are not text.
        for template in ["{", "}", "{nobody}", "{dir"] {
            assert!(
                render(template.as_bytes(), &given, &as_text).is_err(),
                "{template}"
            );
        }
        assert!(render(&[0xff, 0xfe], &given, &as_text).is_err());
    }

    #[test]
    fn a_value_that_needs_escaping_is_refused() {
        for hostile in [
            "a\"b", "a\nb", "a\\b", "a,b", "a{b", "a}b", "a#b", "a'b", "a=b", "$(x)",
        ] {
            let given = values(&[("mode", ParamValue::Enum(hostile.to_owned()))]);
            let refused = render(b"mode = {mode}\n", &given, &as_text).unwrap_err();
            assert_eq!(refused.code, ActionCode::PathRefused, "{hostile:?}");
            // The value is not repeated in the refusal.
            assert!(!refused.detail.contains(hostile), "{}", refused.detail);
        }
        for plain in [
            "plain",
            "a b",
            "C:/Users/someone/state/engines/x",
            "~/x",
            "v1.2-rc_3",
        ] {
            let given = values(&[("mode", ParamValue::Enum(plain.to_owned()))]);
            assert!(render(b"{mode}", &given, &as_text).is_ok(), "{plain}");
        }
    }
}
