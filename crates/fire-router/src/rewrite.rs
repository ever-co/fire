// SPDX-License-Identifier: Apache-2.0
//! `rewrite`: the one place Fire writes a body, and only what the adapter maps (spec F11,
//! D-F11-44, D-F11-90 … D-F11-93).
//!
//! A body is read into a tree that keeps the text of every value as it was written — a number
//! with every digit, a string with its escapes — and the place of every member. A member is
//! moved from one dotted path to another; a member nothing names keeps its place and its
//! bytes, and a part of the tree nothing touched is written out as the bytes it came as. A value
//! is never changed, and nothing is invented here: what is added to an answer is `fill`'s.

use std::collections::{BTreeMap, BTreeSet};

use fire_types::endpoint::RefusalReason;

/// How deep a tree may go.
const DEPTH_MOST: usize = 128;

/// One value of a body, as it was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Node {
    /// An object: its members in their order, each its key's text (escapes and all), the key
    /// read, and its value. `raw` is the object's own text while nothing in it has changed.
    Object {
        members: Vec<(String, String, Node)>,
        raw: Option<String>,
    },
    /// An array, with its text while nothing in it has changed.
    Array {
        items: Vec<Node>,
        raw: Option<String>,
    },
    /// A string, a number, `true`, `false` or `null`: its text as it was written.
    Scalar(String),
}

impl Node {
    /// The text of the value: as it came where nothing changed, and written out where it did.
    pub(crate) fn text(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            Self::Scalar(text) => out.push_str(text),
            Self::Object { raw: Some(raw), .. } | Self::Array { raw: Some(raw), .. } => {
                out.push_str(raw);
            }
            Self::Object { members, raw: None } => {
                out.push('{');
                for (at, (key, _, value)) in members.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    out.push_str(key);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
            Self::Array { items, raw: None } => {
                out.push('[');
                for (at, item) in items.iter().enumerate() {
                    if at > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
        }
    }

    /// The scalar's text read as a JSON string. `None`: it is not one.
    pub(crate) fn as_text(&self) -> Option<String> {
        match self {
            Self::Scalar(text) if text.starts_with('"') => serde_json::from_str(text).ok(),
            _ => None,
        }
    }

    /// The scalar's text read as a number. `None`: it is not one.
    pub(crate) fn as_number(&self) -> Option<f64> {
        match self {
            Self::Scalar(text) if !text.starts_with('"') => text.parse().ok(),
            _ => None,
        }
    }

    /// The member `key` of an object.
    pub(crate) fn member(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Object { members, .. } => members
                .iter()
                .find(|(_, read, _)| read == key)
                .map(|(.., value)| value),
            _ => None,
        }
    }

    /// The items of an array.
    pub(crate) fn items(&self) -> Option<&[Self]> {
        match self {
            Self::Array { items, .. } => Some(items),
            _ => None,
        }
    }

    /// The value at `path`, a dotted path whose steps are keys, each with an optional index.
    pub(crate) fn at(&self, path: &Path) -> Option<&Self> {
        let mut here = self;
        for step in &path.0 {
            here = here.member(&step.key)?;
            if let Some(index) = step.index {
                here = here.items()?.get(index)?;
            }
        }
        Some(here)
    }

    /// A workflow must never choose between two spellings of the same JSON key.
    fn unambiguous(&self) -> bool {
        match self {
            Self::Object { members, .. } => {
                let mut seen = BTreeSet::new();
                members
                    .iter()
                    .all(|(_, key, value)| seen.insert(key) && value.unambiguous())
            }
            Self::Array { items, .. } => items.iter().all(Self::unambiguous),
            Self::Scalar(_) => true,
        }
    }

    /// Only existing inputs may change. Invalidate the cached text along that path,
    /// leaving every other part of the release document intact.
    fn input(&mut self, path: &Path) -> Option<&mut String> {
        let mut here = self;
        for step in &path.0 {
            let Self::Object { members, raw } = here else {
                return None;
            };
            *raw = None;
            here = &mut members.iter_mut().find(|(_, key, _)| *key == step.key)?.2;
            if let Some(index) = step.index {
                let Self::Array { items, raw } = here else {
                    return None;
                };
                *raw = None;
                here = items.get_mut(index)?;
            }
        }
        match here {
            Self::Scalar(text) => Some(text),
            _ => None,
        }
    }

    /// Takes the value at `path` out of the tree. `None`: there is none.
    fn take(&mut self, path: &Path) -> Option<Self> {
        let (last, parents) = path.0.split_last()?;
        let parent = self.object_at(parents, false)?;
        let Self::Object { members, raw } = parent else {
            return None;
        };
        let at = members.iter().position(|(_, read, _)| *read == last.key)?;
        match last.index {
            None => {
                *raw = None;
                Some(members.remove(at).2)
            }
            Some(index) => {
                let Self::Array { items, raw: inner } = &mut members[at].2 else {
                    return None;
                };
                if index >= items.len() {
                    return None;
                }
                *raw = None;
                *inner = None;
                Some(items.remove(index))
            }
        }
    }

    /// Whether [`Node::put`] would put a value at `path`.
    fn can_put(&self, path: &Path) -> bool {
        let Some((last, parents)) = path.0.split_last() else {
            return false;
        };
        if last.index.is_some() || parents.iter().any(|step| step.index.is_some()) {
            return false;
        }
        let mut here = self;
        for step in parents {
            match here.member(&step.key) {
                Some(next @ Self::Object { .. }) => here = next,
                Some(_) => return false,
                None => return matches!(here, Self::Object { .. }),
            }
        }
        matches!(here, Self::Object { .. }) && here.member(&last.key).is_none()
    }

    /// Puts `value` at `path`, making the objects on the way. `false`: something is already
    /// there, or the way passes through what is not an object, and nothing was put.
    fn put(&mut self, path: &Path, value: Self) -> bool {
        let Some((last, parents)) = path.0.split_last() else {
            return false;
        };
        if last.index.is_some() || parents.iter().any(|step| step.index.is_some()) {
            // An index says where in a list a value is; it cannot say where a new one goes.
            return false;
        }
        let Some(Self::Object { members, raw }) = self.object_at(parents, true) else {
            return false;
        };
        if members.iter().any(|(_, read, _)| *read == last.key) {
            return false;
        }
        *raw = None;
        members.push((quoted(&last.key), last.key.clone(), value));
        true
    }

    /// The object at `steps`, its text forgotten on the way down since it is about to change;
    /// with `make`, the objects that are missing are made.
    fn object_at(&mut self, steps: &[Step], make: bool) -> Option<&mut Self> {
        let mut here = self;
        for step in steps {
            let Self::Object { members, raw } = here else {
                return None;
            };
            *raw = None;
            let at = match members.iter().position(|(_, read, _)| *read == step.key) {
                Some(at) => at,
                None if make => {
                    members.push((
                        quoted(&step.key),
                        step.key.clone(),
                        Self::Object {
                            members: Vec::new(),
                            raw: None,
                        },
                    ));
                    members.len() - 1
                }
                None => return None,
            };
            here = &mut members[at].2;
            if let Some(index) = step.index {
                let Self::Array { items, raw } = here else {
                    return None;
                };
                *raw = None;
                here = items.get_mut(index)?;
            }
        }
        matches!(here, Self::Object { .. }).then_some(here)
    }
}

/// A key written as JSON writes it. Keys of a map are the knowledge base's, letters, digits
/// and `_` (its schema's pattern), so nothing in one needs an escape.
fn quoted(key: &str) -> String {
    format!("\"{key}\"")
}

/// One step of a dotted path: a key, and an index into the list it holds.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Step {
    key: String,
    index: Option<usize>,
}

/// A dotted path, `data[0].b64_json`, as an adapter writes one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Path(Vec<Step>);

impl Path {
    /// Reads `text`. `None`: it is not a path of the adapter's pattern.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let word = |part: &str| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        };
        let mut steps = Vec::new();
        for part in text.split('.') {
            let (key, index) = match part.split_once('[') {
                Some((key, rest)) => {
                    let digits = rest.strip_suffix(']')?;
                    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                        return None;
                    }
                    (key, Some(digits.parse().ok()?))
                }
                None => (part, None),
            };
            if !word(key) {
                return None;
            }
            steps.push(Step {
                key: key.to_owned(),
                index,
            });
        }
        Some(Self(steps))
    }
}

/// A map of the adapter, read: each source path with its destination. `None`: a path of it
/// is not one this build can read (`ADAPTER_INVALID`).
pub(crate) fn read_map(map: Option<&BTreeMap<String, String>>) -> Option<Vec<(Path, Path)>> {
    map.map_or_else(
        || Some(Vec::new()),
        |map| {
            map.iter()
                .map(|(from, to)| Some((Path::parse(from)?, Path::parse(to)?)))
                .collect()
        },
    )
}

/// Moves each member of `map` in `tree`. A member that is not there moves nothing, and nor
/// does one whose destination cannot take it — already taken, or reached through what is not an
/// object: a value is never overwritten, and a member that cannot move keeps its place
/// (D-F11-91).
pub(crate) fn apply(tree: &mut Node, map: &[(Path, Path)]) {
    for (from, to) in map {
        if tree.at(from).is_none() || !tree.can_put(to) {
            continue;
        }
        if let Some(value) = tree.take(from) {
            let _ = tree.put(to, value);
        }
    }
}

/// A video workflow starts from the release's graph, never the request (D-F11-101).
/// Each supplied value replaces one scalar. An absent value leaves its default alone.
pub(crate) fn workflow(
    document: &[u8],
    body: &[u8],
    map: &[(Path, Path)],
    limit: u64,
) -> Result<Vec<u8>, RefusalReason> {
    let invalid = RefusalReason::AdapterInvalid;
    if document.len() as u64 > limit {
        return Err(invalid);
    }
    let mut graph = parse(document).map_err(|_| invalid)?;
    let mut targets = BTreeSet::new();
    if !matches!(graph, Node::Object { .. })
        || !graph.unambiguous()
        || !map
            .iter()
            .all(|(_, to)| targets.insert(to) && matches!(graph.at(to), Some(Node::Scalar(_))))
    {
        return Err(invalid);
    }
    if body.len() as u64 > limit {
        return Err(RefusalReason::BodyTooLarge);
    }
    let request = parse(body)?;
    if !request.unambiguous() {
        return Err(RefusalReason::BodyNotJson);
    }
    // Bound the bytes copied even when differently spelled source paths refer to
    // the same array element. Check the final text including the graph itself too.
    let mut room = limit;
    for (from, to) in map {
        let Some(value) = request.at(from) else {
            continue;
        };
        let Node::Scalar(text) = value else {
            return Err(RefusalReason::FieldNotSupported);
        };
        room = room
            .checked_sub(text.len() as u64)
            .ok_or(RefusalReason::BodyTooLarge)?;
        graph.input(to).ok_or(invalid)?.clone_from(text);
    }
    let output = graph.text().into_bytes();
    if output.len() as u64 > limit {
        return Err(RefusalReason::BodyTooLarge);
    }
    Ok(output)
}

/// Removes the top-level members of `tree` that `accepted` does not name.
pub(crate) fn strip(tree: &mut Node, accepted: &[String]) {
    if let Node::Object { members, raw } = tree {
        let before = members.len();
        members.retain(|(_, read, _)| accepted.iter().any(|name| name == read));
        if members.len() != before {
            *raw = None;
        }
    }
}

/// Reads `text` into a tree. `Err`: it is not one JSON value, or nests past the bound.
pub(crate) fn parse(text: &[u8]) -> Result<Node, RefusalReason> {
    let text = std::str::from_utf8(text).map_err(|_| RefusalReason::BodyNotJson)?;
    let mut reader = Reader { text, at: 0 };
    reader.blank();
    let node = reader.value(0).ok_or(RefusalReason::BodyNotJson)?;
    reader.blank();
    if reader.at != text.len() {
        return Err(RefusalReason::BodyNotJson);
    }
    Ok(node)
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn blank(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.text.as_bytes().get(self.at) {
            self.at += 1;
        }
    }

    fn byte(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn value(&mut self, depth: usize) -> Option<Node> {
        if depth > DEPTH_MOST {
            return None;
        }
        let start = self.at;
        match self.byte()? {
            b'{' => {
                self.at += 1;
                let mut members = Vec::new();
                self.blank();
                if self.byte()? == b'}' {
                    self.at += 1;
                } else {
                    loop {
                        self.blank();
                        let key_start = self.at;
                        self.string()?;
                        let key = &self.text[key_start..self.at];
                        let read: String = serde_json::from_str(key).ok()?;
                        self.blank();
                        if self.byte()? != b':' {
                            return None;
                        }
                        self.at += 1;
                        self.blank();
                        let value = self.value(depth + 1)?;
                        members.push((key.to_owned(), read, value));
                        self.blank();
                        match self.byte()? {
                            b',' => self.at += 1,
                            b'}' => {
                                self.at += 1;
                                break;
                            }
                            _ => return None,
                        }
                    }
                }
                Some(Node::Object {
                    members,
                    raw: Some(self.text[start..self.at].to_owned()),
                })
            }
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                self.blank();
                if self.byte()? == b']' {
                    self.at += 1;
                } else {
                    loop {
                        self.blank();
                        items.push(self.value(depth + 1)?);
                        self.blank();
                        match self.byte()? {
                            b',' => self.at += 1,
                            b']' => {
                                self.at += 1;
                                break;
                            }
                            _ => return None,
                        }
                    }
                }
                Some(Node::Array {
                    items,
                    raw: Some(self.text[start..self.at].to_owned()),
                })
            }
            b'"' => {
                self.string()?;
                Some(Node::Scalar(self.text[start..self.at].to_owned()))
            }
            _ => {
                let rest = &self.text[self.at..];
                let word = ["true", "false", "null"]
                    .into_iter()
                    .find(|word| rest.starts_with(word));
                match word {
                    Some(word) => self.at += word.len(),
                    None => self.number()?,
                }
                Some(Node::Scalar(self.text[start..self.at].to_owned()))
            }
        }
    }

    /// Moves past one string, its escapes checked.
    fn string(&mut self) -> Option<()> {
        if self.byte()? != b'"' {
            return None;
        }
        self.at += 1;
        loop {
            match self.byte()? {
                b'"' => {
                    self.at += 1;
                    return Some(());
                }
                b'\\' => {
                    self.at += 1;
                    match self.byte()? {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => self.at += 1,
                        b'u' => {
                            let hex = self.text.get(self.at + 1..self.at + 5)?;
                            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                                return None;
                            }
                            self.at += 5;
                        }
                        _ => return None,
                    }
                }
                byte if byte < 0x20 => return None,
                _ => {
                    // A character of any length: step over it whole.
                    let character = self.text[self.at..].chars().next()?;
                    self.at += character.len_utf8();
                }
            }
        }
    }

    /// Moves past one number of JSON's grammar.
    fn number(&mut self) -> Option<()> {
        let bytes = self.text.as_bytes();
        let start = self.at;
        if bytes.get(self.at) == Some(&b'-') {
            self.at += 1;
        }
        let digits = |reader: &mut Self| {
            let from = reader.at;
            while bytes.get(reader.at).is_some_and(u8::is_ascii_digit) {
                reader.at += 1;
            }
            reader.at > from
        };
        match bytes.get(self.at) {
            Some(b'0') => self.at += 1,
            Some(b'1'..=b'9') => {
                digits(self);
            }
            _ => return None,
        }
        if bytes.get(self.at) == Some(&b'.') {
            self.at += 1;
            if !digits(self) {
                return None;
            }
        }
        if let Some(b'e' | b'E') = bytes.get(self.at) {
            self.at += 1;
            if let Some(b'+' | b'-') = bytes.get(self.at) {
                self.at += 1;
            }
            if !digits(self) {
                return None;
            }
        }
        (self.at > start).then_some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> Vec<(Path, Path)> {
        let map: BTreeMap<String, String> = pairs
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect();
        read_map(Some(&map)).unwrap()
    }

    #[test]
    fn workflow_defaults_are_fresh_for_each_request() {
        let graph = br#"{"node":{"text":"default","seed":42}}"#;
        let paths = map(&[("prompt", "node.text"), ("options.seed", "node.seed")]);
        let first = br#"{"prompt":"one","options":{"seed":0}}"#;
        assert_eq!(
            workflow(graph, first, &paths, 128).unwrap(),
            br#"{"node":{"text":"one","seed":0}}"#
        );
        assert_eq!(
            workflow(graph, br#"{"prompt":"two"}"#, &paths, 128).unwrap(),
            br#"{"node":{"text":"two","seed":42}}"#
        );
        assert_eq!(workflow(graph, b"{}", &paths, 128).unwrap(), graph);
    }

    #[test]
    fn a_mapped_member_moves_and_every_other_keeps_its_bytes() {
        let body = br#"{ "model" : "m",  "prompt":"caf\u00e9 \"x\"", "options": {"seed": 7, "keep" : [1, 2.50]}, "n":1.0 }"#;
        let mut tree = parse(body).unwrap();
        // Untouched, the text is the bytes that came, spaces and all. Moved, each value keeps
        // its bytes; the objects a member left or joined are written without their spaces, and
        // the map's members are taken in the order of their source paths.
        assert_eq!(tree.text().as_bytes(), body);
        apply(
            &mut tree,
            &map(&[("prompt", "input.text"), ("options.seed", "seed")]),
        );
        assert_eq!(
            tree.text(),
            r#"{"model":"m","options":{"keep":[1, 2.50]},"n":1.0,"seed":7,"input":{"text":"caf\u00e9 \"x\""}}"#
        );
    }

    #[test]
    fn a_number_keeps_every_digit_through_a_rewrite() {
        let body = br#"{"a":0.10000000000000000555,"b":12345678901234567,"c":1e2,"d":-0.0}"#;
        let mut tree = parse(body).unwrap();
        apply(&mut tree, &map(&[("a", "x.a"), ("b", "x.b")]));
        let text = tree.text();
        for number in ["0.10000000000000000555", "12345678901234567", "1e2", "-0.0"] {
            assert!(text.contains(number), "{text}");
        }
    }

    #[test]
    fn a_value_is_never_overwritten_and_a_missing_member_moves_nothing() {
        let mut tree = parse(br#"{"a":1,"b":2}"#).unwrap();
        apply(
            &mut tree,
            &map(&[("a", "b"), ("absent", "c"), ("a", "b.c")]),
        );
        // `a` could not go where `b` is, nor below a number: nothing moved, every byte stays.
        assert_eq!(tree.text(), r#"{"a":1,"b":2}"#);
    }

    #[test]
    fn a_path_with_an_index_reads_and_moves_from_a_list() {
        let mut tree = parse(br#"{"data":[{"img":"AAA"}],"x":1}"#).unwrap();
        apply(&mut tree, &map(&[("data[0].img", "data[0].b64_json")]));
        // An index cannot say where a new value goes: nothing moved.
        assert_eq!(tree.text(), r#"{"data":[{"img":"AAA"}],"x":1}"#);
        let path = Path::parse("data[0].img").unwrap();
        assert_eq!(
            tree.at(&path).and_then(Node::as_text).as_deref(),
            Some("AAA")
        );
        for bad in ["", "a..b", "a[", "a[x]", "a[]", "a-b", "a[0]b"] {
            assert!(Path::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn strip_keeps_the_accepted_members_only() {
        let mut tree = parse(br#"{"model":"m","extra":{"x":1},"input":"i"}"#).unwrap();
        strip(&mut tree, &["model".to_owned(), "input".to_owned()]);
        assert_eq!(tree.text(), r#"{"model":"m","input":"i"}"#);
    }

    #[test]
    fn what_is_not_one_json_value_is_refused() {
        for body in [
            &b""[..],
            b"{",
            b"{\"a\":}",
            b"[1,]",
            b"{} x",
            b"01",
            b"1.",
            b"\"\x01\"",
            b"nul",
        ] {
            assert_eq!(parse(body), Err(RefusalReason::BodyNotJson), "{body:?}");
        }
        let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
        assert_eq!(parse(deep.as_bytes()), Err(RefusalReason::BodyNotJson));
    }
}
