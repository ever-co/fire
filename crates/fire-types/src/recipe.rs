// SPDX-License-Identifier: Apache-2.0
//! A recipe, exactly as the knowledge base's signed schema defines it (spec F04, D-F04-5).
//!
//! `ever-co/fire-kb/schema/1/recipe.schema.json` is the contract and **wins over these types**:
//! each one requires what the schema requires, leaves optional what it leaves optional, lists
//! exactly its enumeration members, and refuses a field it does not name. The schema's objects
//! are closed, so an unknown field is a mistake and not an extension.
//!
//! Three tests hold the line. `kb::schema::contract_points` lists every enumeration, required
//! list, pattern and property set of this module; a unit test compares that table with what
//! these types generate; `tests/kb_schema_drift.rs` compares it with the knowledge base's own
//! files when `FIRE_KB_SCHEMA_DIR` names a checkout; and `tests/kb_compiled_release.rs` reads
//! every recipe of a real compiled release through [`Recipe`].
//!
//! Nothing here is behaviour. Which variant applies, what a parameter resolves to, whether a
//! path leaves its root: those are `fire-recipe`'s. What this module does decide is the *shape*
//! of a value, because three crates read it: [`Value`] is a literal or exactly one reference,
//! and [`FirePath`] is split into its parts by one function, [`FirePath::parts`].
//!
//! What "absent" means, for every optional field: the recipe does not state it. Absent is never
//! an empty list read as "none allowed", never nought and never `false`; each field says what a
//! reader does then.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Number;

use crate::kb::priors::Backend;
use crate::kb::{FactPath, KbDate, Predicate, SourceRef};
use crate::{KbRef, StepKind};

/// The shape of a parameter's name, and of a capture's name, as the schema states it.
pub const PARAM_NAME_PATTERN: &str = "^[a-z][a-z0-9_]*$";

/// The shape of one whole reference to a declared parameter, as the schema states it.
pub const PARAM_REF_PATTERN: &str = r"^\{[a-z][a-z0-9_]*\}$";

/// The shape of a literal: any text with no brace in it, as the schema states it.
pub const LITERAL_PATTERN: &str = "^[^{}]*$";

/// The shape of a path under Fire's roots, as the schema states it.
pub const FIRE_PATH_PATTERN: &str = r"^(?:\{(?:[a-z][a-z0-9_]*|pin\.(?:build|version))\}|[A-Za-z0-9_])(?:\{(?:[a-z][a-z0-9_]*|pin\.(?:build|version))\}|[A-Za-z0-9 ._/-])*$";

/// The shape of a path inside a folder Fire made — an environment, a tool's unpacked folder, a
/// model's folder — as the schema states it (`folder_path`): relative, forward slashes, each
/// component starting with a letter, a digit or an underscore.
pub const FOLDER_PATH_PATTERN: &str =
    "^[A-Za-z0-9_][A-Za-z0-9 ._-]*(/[A-Za-z0-9_][A-Za-z0-9 ._-]*)*$";

/// The shape of the literal a [`Prefixed`] value begins with, as the schema states it.
pub const PREFIX_PATTERN: &str = "^[A-Za-z0-9._:=/@,+-]+$";

/// The shape of the text before the secret in a [`KeyFile`](crate::service::KeyFile), as the
/// schema states it: printable ASCII with no brace.
pub const KEY_TEXT_PATTERN: &str = "^[ -z|~]+$";

/// The shape of how a [`KeyFile`](crate::service::KeyFile)'s name ends, as the schema states it.
pub const NAME_ENDING_PATTERN: &str = r"^\.[a-z0-9]{1,8}$";

/// The longest a literal, and a path under Fire's roots, may be, in characters.
const TEXT_MAX: usize = 256;

/// The longest a prefix may be, in characters.
const PREFIX_MAX: usize = 64;

/// The longest the text before the secret in a settings file may be, in characters.
const KEY_TEXT_MAX: usize = 64;

/// The longest a file name's ending may be after its dot, in characters.
const NAME_ENDING_MAX: usize = 8;

/// Whether `text` is shaped like a parameter's name ([`PARAM_NAME_PATTERN`]).
fn is_param_name(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes.next().is_some_and(|first| first.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A string that is not the shape its type asks for.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ShapeError {
    /// Text and a reference in one value: `--name={value}`. One value is a literal or exactly
    /// one reference, never both (spec F04, D-F04-13: `ARG_MIXED_TEMPLATE`).
    #[error("a value mixes text and a reference, or holds a brace that opens none: {0}")]
    MixedTemplate(String),
    /// A brace in a literal.
    #[error("a literal holds a brace: {0}")]
    BraceInLiteral(String),
    /// Not `{name}` with a parameter's name inside.
    #[error("not one reference to a parameter: {0}")]
    NotAReference(String),
    /// Longer than the schema allows.
    #[error("longer than {TEXT_MAX} characters: {0}")]
    TooLong(String),
    /// Not a path under Fire's roots: empty, absolute, holding `..`, a character outside the
    /// schema's set, or a brace that opens neither a parameter nor a built-in reference.
    #[error("not a path under Fire's roots: {0}")]
    NotAFirePath(String),
    /// Not a path inside a folder: empty, absolute, holding `..` or a reference, a component that
    /// starts with a dot, a dash or a space, or a character outside the schema's set.
    #[error("not a path inside a folder: {0}")]
    NotAFolderPath(String),
    /// Not a prefix: empty, longer than the schema allows, or holding a space, a quote, a brace
    /// or another character outside the schema's set.
    #[error("not a prefix: {0}")]
    NotAPrefix(String),
    /// Not a text that may stand before a secret in its file: empty, longer than the schema
    /// allows, or holding a line break, a brace or anything else but printable ASCII.
    #[error("not one line of text to stand before a secret: {0:?}")]
    NotAKeyText(String),
    /// Not the ending of a file's name: a dot, then one to eight lowercase letters or digits.
    #[error("not the ending of a file's name: {0:?}")]
    NotANameEnding(String),
}

// ── the string shapes ────────────────────────────────────────────────────────

/// A value written out in the recipe. It has no brace in it, so nothing is ever substituted
/// into it. It may be empty.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Literal(String);

impl Literal {
    /// The text as it is written.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Literal {
    type Err = ShapeError;

    fn from_str(text: &str) -> Result<Self, ShapeError> {
        if text.contains(['{', '}']) {
            Err(ShapeError::BraceInLiteral(text.to_owned()))
        } else if text.chars().count() > TEXT_MAX {
            Err(ShapeError::TooLong(text.to_owned()))
        } else {
            Ok(Self(text.to_owned()))
        }
    }
}

/// One whole reference to a declared parameter, written `{name}`. This type holds the name.
///
/// In a service definition three names are not a recipe's parameters but Fire's own, filled in
/// when the process starts: see [`crate::service::ServiceRef`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParamRef(String);

impl ParamRef {
    /// The parameter's name, without the braces.
    pub fn name(&self) -> &str {
        &self.0
    }
}

impl FromStr for ParamRef {
    type Err = ShapeError;

    fn from_str(text: &str) -> Result<Self, ShapeError> {
        text.strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
            .filter(|name| is_param_name(name))
            .map(|name| Self(name.to_owned()))
            .ok_or_else(|| ShapeError::NotAReference(text.to_owned()))
    }
}

impl fmt::Display for ParamRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{{{}}}", self.0)
    }
}

/// One whole value: a literal with no brace in it, or exactly one reference to a declared
/// parameter. Text and a reference are never mixed in one value, so a substitution can neither
/// add a value nor change what the text around it means.
///
/// A mixture is refused when the recipe is read, with [`ShapeError::MixedTemplate`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Value {
    /// Text, used as it is written.
    Literal(Literal),
    /// The value of one parameter, substituted whole.
    Ref(ParamRef),
}

impl FromStr for Value {
    type Err = ShapeError;

    fn from_str(text: &str) -> Result<Self, ShapeError> {
        if let Ok(reference) = text.parse::<ParamRef>() {
            return Ok(Self::Ref(reference));
        }
        match text.parse::<Literal>() {
            Ok(literal) => Ok(Self::Literal(literal)),
            Err(ShapeError::BraceInLiteral(_)) => Err(ShapeError::MixedTemplate(text.to_owned())),
            Err(other) => Err(other),
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Literal(literal) => f.write_str(literal.as_str()),
            Self::Ref(reference) => reference.fmt(f),
        }
    }
}

/// An artifact a step names: the id of a pin of the release, or one parameter whose value is
/// such an id. Never an address: a recipe has no field in which one could be written.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ArtifactRef {
    /// The pin's id, written out.
    Id(KbRef),
    /// A parameter of type `ref: artifact`.
    Param(ParamRef),
}

impl FromStr for ArtifactRef {
    type Err = ShapeError;

    fn from_str(text: &str) -> Result<Self, ShapeError> {
        if text.contains(['{', '}']) {
            text.parse().map(Self::Param)
        } else {
            Ok(Self::Id(KbRef::from(text)))
        }
    }
}

impl fmt::Display for ArtifactRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Id(id) => f.write_str(id.as_str()),
            Self::Param(reference) => reference.fmt(f),
        }
    }
}

/// The built-in references, a closed list. Each is the `build` or the `version` of the pin of
/// the recipe's subject article, as the release states it. A built-in stands only inside a
/// [`FirePath`]; it is never an argument, an environment value or a parameter's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum BuiltinRef {
    /// The subject's pinned build.
    #[serde(rename = "{pin.build}")]
    PinBuild,
    /// The subject's pinned version.
    #[serde(rename = "{pin.version}")]
    PinVersion,
}

impl BuiltinRef {
    /// The reference as a recipe writes it, braces included.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PinBuild => "{pin.build}",
            Self::PinVersion => "{pin.version}",
        }
    }
}

/// One part of a [`FirePath`], in the order they are written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathPart<'a> {
    /// Text, used as it is written. It may hold `/`.
    Text(&'a str),
    /// The value of a declared parameter, by its name.
    Param(&'a str),
    /// One of the built-in references.
    Builtin(BuiltinRef),
}

/// A path under Fire's roots (`engines/…`, `envs/…`, `models/…`), usually starting with a
/// `fire_path` parameter. Relative to the state root, with forward slashes; never absolute,
/// never `..`.
///
/// It is the one place a reference may stand inside a longer string: a brace opens exactly one
/// reference, `{name}` for a declared parameter or one of [`BuiltinRef`], and nothing else has
/// a brace in it. [`FirePath::parts`] is the one function that splits it.
///
/// This is the path **as the recipe writes it**. Whether it still lies under one of its roots
/// after substitution is checked by `fire-recipe` for every value its parameters may take.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FirePath(String);

impl FirePath {
    /// The path as it is written, references included.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The path's parts, in order. Joining them — text as it is, a reference in its braces —
    /// gives the path back.
    pub fn parts(&self) -> Vec<PathPart<'_>> {
        // The text was checked when the value was made, so every brace opens one reference.
        Self::split(&self.0).unwrap_or_default()
    }

    /// Splits `text` at its references, or says that a brace in it opens none.
    fn split(text: &str) -> Option<Vec<PathPart<'_>>> {
        let mut parts = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            let Some(open) = rest.find(['{', '}']) else {
                parts.push(PathPart::Text(rest));
                break;
            };
            if open > 0 {
                parts.push(PathPart::Text(&rest[..open]));
            }
            // A closing brace that closes nothing opens no reference.
            if !rest[open..].starts_with('{') {
                return None;
            }
            let close = rest[open..].find('}')? + open;
            let reference = &rest[open..=close];
            let name = &rest[open + 1..close];
            if reference == BuiltinRef::PinBuild.as_str() {
                parts.push(PathPart::Builtin(BuiltinRef::PinBuild));
            } else if reference == BuiltinRef::PinVersion.as_str() {
                parts.push(PathPart::Builtin(BuiltinRef::PinVersion));
            } else if is_param_name(name) {
                parts.push(PathPart::Param(name));
            } else {
                return None;
            }
            rest = &rest[close + 1..];
        }
        Some(parts)
    }

    fn check(text: &str) -> bool {
        if text.is_empty() || text.chars().count() > TEXT_MAX {
            return false;
        }
        let Some(parts) = Self::split(text) else {
            return false;
        };
        let plain = |found: char| found.is_ascii_alphanumeric() || " ._/-".contains(found);
        let texts_fit = parts.iter().all(|part| match part {
            PathPart::Text(piece) => piece.chars().all(plain),
            PathPart::Param(_) | PathPart::Builtin(_) => true,
        });
        // The first character is a reference, a letter, a digit or an underscore: never a
        // separator, a dot, a dash or a space.
        let starts_well = match parts.first() {
            Some(PathPart::Text(piece)) => piece
                .chars()
                .next()
                .is_some_and(|first| first.is_ascii_alphanumeric() || first == '_'),
            Some(_) => true,
            None => false,
        };
        texts_fit && starts_well && text.split('/').all(|component| component != "..")
    }
}

impl FromStr for FirePath {
    type Err = ShapeError;

    fn from_str(text: &str) -> Result<Self, ShapeError> {
        if Self::check(text) {
            Ok(Self(text.to_owned()))
        } else {
            Err(ShapeError::NotAFirePath(text.to_owned()))
        }
    }
}

/// How many components a path of a build's folder may have (spec F05, D-F05-34).
pub const BUILD_FOLDER_DEPTH: usize = 8;

/// Whether a component is a name some supported system keeps for a device, whatever stands
/// after a dot and in any letter case.
fn is_device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches(' ')
        .to_ascii_lowercase();
    ["con", "prn", "aux", "nul"].contains(&stem.as_str())
        || ["com", "lpt"].iter().any(|device| {
            stem.strip_prefix(device)
                .is_some_and(|rest| rest.len() == 1 && rest.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// Why `paths` are not the paths of one build's folder, or `None` when they are (spec F05,
/// D-F05-34). A path of a build's folder is the first name in the store that is not a digest,
/// so it is held to more than a [`FolderPath`]'s form, and to the same rule on every system:
/// at most [`BUILD_FOLDER_DEPTH`] components; no component that ends in a dot or a space, and
/// none a system reserves for a device; no two paths equal without regard to letter case; and
/// no path a folder of another.
pub fn build_folder_refusal(paths: &[&str]) -> Option<String> {
    for path in paths {
        if !FolderPath::check(path) {
            return Some(format!(
                "`{}` is not a path inside a folder: relative, with forward slashes, each \
                 component of letters, digits, space, dot, underscore and dash and starting \
                 with a letter, a digit or an underscore, {TEXT_MAX} characters at most",
                path.escape_default()
            ));
        }
        if path.split('/').count() > BUILD_FOLDER_DEPTH {
            return Some(format!(
                "`{path}` has more than {BUILD_FOLDER_DEPTH} components"
            ));
        }
        for component in path.split('/') {
            if component.ends_with(['.', ' ']) {
                return Some(format!(
                    "`{component}` of `{path}` ends in a dot or a space"
                ));
            }
            if is_device_name(component) {
                return Some(format!(
                    "`{component}` of `{path}` is a name a system keeps for a device"
                ));
            }
        }
    }
    // Without regard to letter case: two names that differ only by it are one name on some
    // systems and two on others.
    let mut folded = std::collections::BTreeSet::new();
    for path in paths {
        if !folded.insert(path.to_ascii_lowercase()) {
            return Some(format!(
                "two paths of the folder are `{path}`, or are but for letter case"
            ));
        }
    }
    // No file of the folder is a folder of another: every folder above a file is no file.
    for path in &folded {
        for (at, _) in path.match_indices('/') {
            if folded.contains(&path[..at]) {
                return Some(format!(
                    "`{}` is a file of the folder and a folder of another of its files",
                    &path[..at]
                ));
            }
        }
    }
    None
}

/// The path of a file inside a folder Fire made: an environment, a tool's unpacked folder, a
/// model's folder (spec F01, D-F01-56; the knowledge base's `KR-FREQ-5`, `6` and `8`). Relative
/// to that folder, with forward slashes; each component starts with a letter, a digit or an
/// underscore, so the path can neither leave the folder nor name a hidden file, and it holds no
/// reference.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FolderPath(String);

impl FolderPath {
    /// The path as it is written.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The path's components, in order. Never empty.
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }

    fn check(text: &str) -> bool {
        let plain = |found: char| found.is_ascii_alphanumeric() || " ._-".contains(found);
        !text.is_empty()
            && text.chars().count() <= TEXT_MAX
            && text.split('/').all(|component| {
                component
                    .chars()
                    .next()
                    .is_some_and(|first| first.is_ascii_alphanumeric() || first == '_')
                    && component.chars().all(plain)
            })
    }
}

impl FromStr for FolderPath {
    type Err = ShapeError;

    fn from_str(text: &str) -> Result<Self, ShapeError> {
        if Self::check(text) {
            Ok(Self(text.to_owned()))
        } else {
            Err(ShapeError::NotAFolderPath(text.to_owned()))
        }
    }
}

impl fmt::Display for FolderPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The literal a [`Prefixed`] value begins with: one to sixty-four characters, with no space, no
/// quote and no brace in it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Prefix(String);

impl Prefix {
    /// The text as it is written.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Prefix {
    type Err = ShapeError;

    fn from_str(text: &str) -> Result<Self, ShapeError> {
        let fits = |found: char| found.is_ascii_alphanumeric() || "._:=/@,+-".contains(found);
        if !text.is_empty() && text.chars().count() <= PREFIX_MAX && text.chars().all(fits) {
            Ok(Self(text.to_owned()))
        } else {
            Err(ShapeError::NotAPrefix(text.to_owned()))
        }
    }
}

impl fmt::Display for Prefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The text that stands before the secret in the file a program reads its key from (spec F10,
/// D-F10-142): one to sixty-four characters of printable ASCII, with no brace. It is one line,
/// so a definition can state no setting of its own above the key, and it is no template.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyText(String);

impl KeyText {
    /// The text as it is written.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for KeyText {
    type Err = ShapeError;

    fn from_str(text: &str) -> Result<Self, ShapeError> {
        let fits = |found: char| matches!(found, ' '..='z' | '|' | '~');
        if !text.is_empty() && text.chars().count() <= KEY_TEXT_MAX && text.chars().all(fits) {
            Ok(Self(text.to_owned()))
        } else {
            Err(ShapeError::NotAKeyText(text.to_owned()))
        }
    }
}

impl fmt::Display for KeyText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// How the name of the file a program reads its key from ends (spec F10, D-F10-142): a dot, then
/// one to eight lowercase letters or digits. It names no folder and no other file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NameEnding(String);

impl NameEnding {
    /// The ending as it is written, its dot included.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for NameEnding {
    type Err = ShapeError;

    fn from_str(text: &str) -> Result<Self, ShapeError> {
        let fits = |found: char| found.is_ascii_lowercase() || found.is_ascii_digit();
        let holds = text.strip_prefix('.').is_some_and(|ending| {
            (1..=NAME_ENDING_MAX).contains(&ending.len()) && ending.chars().all(fits)
        });
        if holds {
            Ok(Self(text.to_owned()))
        } else {
            Err(ShapeError::NotANameEnding(text.to_owned()))
        }
    }
}

impl fmt::Display for NameEnding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Serialisation, deserialisation and the schema of a type that is written as one string.
macro_rules! string_shape {
    ($type:ty, $name:literal, $schema:expr) => {
        impl Serialize for $type {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                Cow::<'de, str>::deserialize(deserializer)?
                    .parse()
                    .map_err(serde::de::Error::custom)
            }
        }

        impl JsonSchema for $type {
            fn schema_name() -> Cow<'static, str> {
                Cow::Borrowed($name)
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                $schema
            }
        }
    };
}

impl fmt::Display for Literal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Display for FirePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

string_shape!(
    Literal,
    "Literal",
    json_schema!({ "type": "string", "maxLength": 256, "pattern": LITERAL_PATTERN })
);
string_shape!(
    ParamRef,
    "ParamRef",
    json_schema!({ "type": "string", "pattern": PARAM_REF_PATTERN })
);
string_shape!(
    Value,
    "Value",
    json_schema!({
        "description": "One whole value: a literal with no brace in it, or exactly one reference to a declared parameter.",
        "oneOf": [
            { "type": "string", "maxLength": 256, "pattern": LITERAL_PATTERN },
            { "type": "string", "pattern": PARAM_REF_PATTERN }
        ]
    })
);
string_shape!(
    ArtifactRef,
    "ArtifactRef",
    json_schema!({
        "description": "The id of a pin of the release, or one reference to a parameter that holds one.",
        "type": "string"
    })
);
string_shape!(
    FirePath,
    "FirePath",
    json_schema!({
        "type": "string",
        "minLength": 1,
        "maxLength": 256,
        "pattern": FIRE_PATH_PATTERN,
        "not": { "pattern": r"(^|/)\.\.(/|$)" }
    })
);
string_shape!(
    FolderPath,
    "FolderPath",
    json_schema!({
        "type": "string",
        "minLength": 1,
        "maxLength": 256,
        "pattern": FOLDER_PATH_PATTERN
    })
);
string_shape!(
    Prefix,
    "Prefix",
    json_schema!({
        "type": "string",
        "minLength": 1,
        "maxLength": 64,
        "pattern": PREFIX_PATTERN
    })
);
string_shape!(
    KeyText,
    "KeyText",
    json_schema!({
        "type": "string",
        "minLength": 1,
        "maxLength": 64,
        "pattern": KEY_TEXT_PATTERN
    })
);
string_shape!(
    NameEnding,
    "NameEnding",
    json_schema!({ "type": "string", "pattern": NAME_ENDING_PATTERN })
);

/// The constant `true`: a field that may only say yes or be absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct True;

impl Serialize for True {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bool(true)
    }
}

impl<'de> Deserialize<'de> for True {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if bool::deserialize(deserializer)? {
            Ok(Self)
        } else {
            Err(serde::de::Error::custom(
                "only `true` may be written here; leave the field out instead of `false`",
            ))
        }
    }
}

impl JsonSchema for True {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("True")
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "const": true })
    }
}

// ── the recipe ───────────────────────────────────────────────────────────────

/// The schema a recipe file states: the one this build reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum RecipeSchema {
    /// Schema major 1.
    #[serde(rename = "ever-fire/recipe@1")]
    V1,
}

/// What a recipe does to its subject. One recipe is one verb on one subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verb {
    /// Put the subject on the machine.
    Install,
    /// Take over an install Fire did not make.
    Adopt,
    /// Change the subject's settings.
    Configure,
    /// Start the subject's server.
    Serve,
    /// Prove the subject works.
    Verify,
    /// Measure it.
    Benchmark,
    /// Try configurations and keep the best.
    Tune,
    /// Replace it with a newer pin.
    Update,
    /// Remove it.
    Uninstall,
    /// Undo an install, where the recipe declares how.
    Rollback,
}

/// One recipe: `<subject folder>/recipes/<verb>.yaml`, as `index/recipes.json` carries it.
///
/// The safety class and the consent flags are **not** here. The knowledge base's validator
/// computes them into the index beside the recipe, and Fire computes them again itself
/// (spec F04, D-F04-7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    /// The schema the file was written for.
    pub schema: RecipeSchema,
    /// The recipe's id, `<subject>/<verb>`.
    pub id: KbRef,
    /// The article the recipe is about, `<type>.<slug>`.
    pub subject: KbRef,
    /// What it does to the subject.
    pub verb: Verb,
    /// One or two sentences for a person.
    pub summary: String,
    /// The typed parameters, by name. A name carries no meaning (spec F04, D-F04-11). Empty:
    /// the recipe has none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, RecipeParam>,
    /// Conditions that must all hold for any variant to be offered. Empty: none is stated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<Predicate>,
    /// Conditions that must all be false. Empty: none is stated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<Predicate>,
    /// The variants, at least one. Which applies is decided by `fire_recipe::select`.
    pub variants: Vec<RecipeVariant>,
}

/// The type of a parameter. There is no string type: nothing free-form can be a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    /// One of the recipe's `values`.
    Enum,
    /// A whole number inside the recipe's `range`.
    Int,
    /// Yes or no. It appears only as the condition of a conditional argument.
    Bool,
    /// A reference of the kind `ref` names.
    Ref,
}

/// What a `ref` parameter refers to. Each kind has one meaning and reads no fact, except
/// `artifact`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RefKind {
    /// A path under Fire's roots: the parameter's `default`, with the built-in references
    /// filled in.
    FirePath,
    /// The id of a pin, read from the fact the parameter names.
    Artifact,
    /// The service instance registered for the slot.
    Service,
    /// The stored file of the model the recipe is run for.
    Model,
    /// That model's id, as the plan names it (`model.<slug>`), so that an engine can serve the
    /// model under the name a client asks for.
    ModelId,
    /// The port chosen when the service starts. It has no value before that.
    Port,
    /// The stored file of one part of that model — its artifact's `parts`, by the role the
    /// parameter's `part` names (the knowledge base's K07; spec F01, D-F01-47).
    ModelPart,
    /// The folder Fire lays out for that model, when its build states a `folder` (spec F04,
    /// D-F04-175; the knowledge base's `KR-FREQ-4`). A build of one file has none.
    ModelFolder,
}

/// Where a parameter's value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParamSource {
    /// The plan.
    Plan,
    /// The machine profile, or what is installed.
    Profile,
    /// The brain's answer of that name, else the default.
    Brain,
    /// The user's constraint or answer of that name, else the default.
    User,
}

/// The inclusive range of an `int` parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParamRange {
    /// The lowest value allowed.
    pub min: i64,
    /// The highest value allowed.
    pub max: i64,
}

/// A parameter's default, as the recipe writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ParamDefault {
    /// For a `bool`.
    Bool(bool),
    /// For an `int`.
    Int(i64),
    /// For an `enum`: one of its values. For a `ref: fire_path`: the path, which holds
    /// references and is read as a [`FirePath`] by `fire-recipe`.
    Text(String),
}

/// One typed parameter.
///
/// `from: plan` or `from: profile` with a type of `enum`, `int`, `bool` or `ref: artifact`
/// reads the fact named by `fact` and has no `default`: a fact the machine does not report
/// leaves the parameter without a value, and the recipe is then not offered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecipeParam {
    /// The parameter's type.
    #[serde(rename = "type")]
    pub kind: ParamType,
    /// For an `enum`: the values it may take. Absent for every other type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<String>>,
    /// For an `int`: the range it must lie in. Absent for every other type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<ParamRange>,
    /// For a `ref`: what it refers to. Absent for every other type.
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<RefKind>,
    /// For a `ref: model_part`, and for it only: the role of the model's part whose stored
    /// file this parameter is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// The value used when the source gives none. Absent: there is no fallback, and a
    /// parameter with no value is unresolved; nothing is ever resolved to nought or to an
    /// empty string in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<ParamDefault>,
    /// Where the value comes from.
    pub from: ParamSource,
    /// The fact this parameter reads: a path into the plan when `from` is `plan`, into the
    /// machine profile or what is installed when `from` is `profile`. Absent: the parameter
    /// reads no fact — it is a `ref` with a meaning of its own, or it is answered by the brain
    /// or the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fact: Option<FactPath>,
    /// A line for a person. Absent: none was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub describe: Option<String>,
}

/// One variant of a recipe: the steps for the machines its `when` holds on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecipeVariant {
    /// The variant's id, unique in its recipe.
    pub id: String,
    /// The condition under which the variant applies.
    pub when: Predicate,
    /// Among the variants that apply, the highest priority is selected; 0 to 100.
    pub priority: u32,
    /// For a variant that installs an engine: the backend its build runs a model on, which is
    /// the backend of the engine's candidates on a machine that selects it (spec F09,
    /// D-F09-70). Absent: the variant does not say, and the engine article's list is read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<Backend>,
    /// The known-bad combinations the variant's `when` keeps off a machine: fix articles, by id
    /// (spec F04, D-F04-177; the knowledge base's `KR-FREQ-12`). It selects nothing: `when`
    /// decides. Empty: the variant states none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guards: Vec<KbRef>,
    /// What the variant rests on.
    pub provenance: Provenance,
    /// What the recipe does, in order. At least one step.
    pub steps: Vec<RecipeStep>,
    /// What proves it worked, run at the end of the variant inside the same plan step. Empty:
    /// the variant states no proof of its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verify: Vec<RecipeStep>,
    /// What may follow a failed step, by the step's id, in the recipe's order. A step with no
    /// entry has one alternative: the run stops.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub on_failure: BTreeMap<String, Vec<Alternative>>,
    /// How the variant is undone.
    pub rollback: Rollback,
}

/// How a variant is undone.
#[derive(Debug, Clone, PartialEq)]
pub enum Rollback {
    /// Fire derives each inverse from what it recorded.
    Auto,
    /// The recipe declares the steps, at least one.
    Steps(Vec<RecipeStep>),
}

impl Serialize for Rollback {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Auto => serializer.serialize_str("auto"),
            Self::Steps(steps) => steps.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Rollback {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Written {
            Word(String),
            Steps(Vec<RecipeStep>),
        }
        match Written::deserialize(deserializer)? {
            Written::Word(word) if word == "auto" => Ok(Self::Auto),
            Written::Word(word) => Err(serde::de::Error::custom(format!(
                "`rollback` is `auto` or a list of steps, not `{word}`"
            ))),
            Written::Steps(steps) => Ok(Self::Steps(steps)),
        }
    }
}

impl JsonSchema for Rollback {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Rollback")
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let steps = generator.subschema_for::<Vec<RecipeStep>>();
        json_schema!({ "anyOf": [{ "const": "auto" }, steps] })
    }
}

/// Whether a variant was run on a real machine or derived from sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProvenanceStatus {
    /// Run by this project, on the machines `verified_on` lists.
    Verified,
    /// Read from the sources `derived_from` lists, and not yet run by this project.
    Derived,
}

/// What a variant rests on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    /// Verified or derived.
    pub status: ProvenanceStatus,
    /// The machines it was run on. Stated exactly when the status is `verified`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verified_on: Vec<VerifiedOn>,
    /// The sources it was read from. Stated exactly when the status is `derived`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_from: Vec<SourceRef>,
}

/// One machine a variant was run on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerifiedOn {
    /// The hardware class, `<family>.<tier>`.
    pub class: String,
    /// The operating system, as a family and optional words after it.
    pub os: String,
    /// The day it was run.
    pub date: KbDate,
    /// The result row or run log that shows it, `row:<id>` or `run:<id>`.
    pub evidence: String,
}

/// What an alternative does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AltDo {
    /// Run the step again, with one parameter changed when `with` says so.
    Retry,
    /// Continue with another variant of the recipe.
    SwitchVariant,
    /// Record the step as skipped and go on.
    Skip,
    /// Return to the plan with the reason.
    AmendPlan,
    /// Stop the run as failed.
    Abort,
}

/// The change a `retry` makes to one parameter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum AltWith {
    /// The other value of a `bool`.
    Bool(bool),
    /// A named transform (`half`, `minus_<n>`), or another value of the parameter's `enum`.
    Word(String),
}

/// One thing a recipe declares may follow a failed step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Alternative {
    /// The alternative's id, which a decision names.
    pub alt: String,
    /// What it does.
    #[serde(rename = "do")]
    pub action: AltDo,
    /// For `switch_variant`: the variant, or the recipe, to continue with. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// The condition under which the alternative is eligible. Absent: it always is. A
    /// condition over a fact that is not known is not eligible.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<Predicate>,
    /// For `retry`: exactly one parameter and the change made to it. Absent: the step is run
    /// again unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with: Option<BTreeMap<String, AltWith>>,
}

// ── argument arrays and environments ─────────────────────────────────────────

/// A conditional element of an argument array: its value is added when the named `bool`
/// parameter is true, and nothing is added otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArgvIf {
    /// The name of a `bool` parameter.
    #[serde(rename = "if")]
    pub condition: String,
    /// What is added: a literal, not empty, or exactly one reference to a parameter of the
    /// recipe (spec F04, D-F04-105).
    pub then: Value,
}

/// A literal followed by exactly one reference, handed over as **one** argument or one
/// environment value: `{ "prefix": "127.0.0.1:", "ref": "{port}" }` (spec F04, D-F04-172; the
/// knowledge base's `KR-FREQ-3`). Not a template: one literal, then one reference, and nothing
/// after it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Prefixed {
    /// The literal the value begins with.
    pub prefix: Prefix,
    /// The reference whose value follows it: a declared parameter, or in a service definition one
    /// of the definition's own references.
    #[serde(rename = "ref")]
    pub reference: ParamRef,
}

/// One element of an argument array. The array is handed to the operating system as an array:
/// there is no shell and no command line. One reference becomes one element.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ArgvItem {
    /// One whole value.
    Value(Value),
    /// A literal that is there only when a `bool` parameter is true.
    If(ArgvIf),
    /// A literal followed by one reference, as one element.
    Prefixed(Prefixed),
}

/// One environment value: one whole value, or a literal followed by one reference.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum EnvValue {
    /// One whole value.
    Value(Value),
    /// A literal followed by one reference, as one value.
    Prefixed(Prefixed),
}

impl EnvValue {
    /// The one whole value, when the environment value is one.
    pub const fn whole(&self) -> Option<&Value> {
        match self {
            Self::Value(value) => Some(value),
            Self::Prefixed(_) => None,
        }
    }

    /// The reference the value reads, when it reads one: a whole reference, or a prefixed one.
    pub const fn reference(&self) -> Option<&ParamRef> {
        match self {
            Self::Value(Value::Ref(reference)) => Some(reference),
            Self::Value(Value::Literal(_)) => None,
            Self::Prefixed(prefixed) => Some(&prefixed.reference),
        }
    }
}

impl From<Value> for EnvValue {
    fn from(value: Value) -> Self {
        Self::Value(value)
    }
}

/// Environment values a program is started with, by name. Empty: the step adds none.
pub type Env = BTreeMap<String, EnvValue>;

// ── the steps ────────────────────────────────────────────────────────────────

/// One step of the closed vocabulary: one member per kind, each a closed object.
///
/// Every member carries the three fields every step has: `id`, unique in its variant;
/// `irreversible`, absent when the recipe does not say (which is not "reversible": Fire
/// decides that from the kind, spec F04 D-F04-17); and `note`, a line for a person.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecipeStep {
    /// Download one pinned artifact into the store and verify it.
    Fetch(FetchStep),
    /// Unpack an artifact into a folder under Fire's roots.
    Unpack(UnpackStep),
    /// Reference a model file found on the machine, without moving it.
    Link(LinkStep),
    /// Create a Python environment from a hash-locked list.
    PyEnv(PyEnvStep),
    /// Run a pinned container image.
    Container(ContainerStep),
    /// Run a program from a pinned archive with an argument array. Never a shell.
    Run(RunStep),
    /// Write one file from a template shipped in the release.
    WriteFile(WriteFileStep),
    /// Change one operating-system setting.
    OsSetting(OsSettingStep),
    /// Install pinned packages with the system's package manager.
    Pkg(PkgStep),
    /// Run a pinned installer.
    Installer(InstallerStep),
    /// Register, start, stop, restart or unregister a service.
    Service(ServiceStep),
    /// Check a fact of the machine as it is now.
    Probe(ProbeStep),
    /// Ask a service this Fire supervises, on the loopback address.
    HttpCheck(HttpCheckStep),
    /// Run a benchmark profile against a service.
    Benchmark(BenchmarkStep),
    /// Ask the user a prepared question.
    Ask(AskStep),
    /// Wait until a condition holds.
    Wait(WaitStep),
    /// Restart the machine.
    Reboot(RebootStep),
}

/// The three fields every step has, read from whichever member it is.
macro_rules! every_step {
    ($step:expr, $field:ident) => {
        match $step {
            RecipeStep::Fetch(step) => &step.$field,
            RecipeStep::Unpack(step) => &step.$field,
            RecipeStep::Link(step) => &step.$field,
            RecipeStep::PyEnv(step) => &step.$field,
            RecipeStep::Container(step) => &step.$field,
            RecipeStep::Run(step) => &step.$field,
            RecipeStep::WriteFile(step) => &step.$field,
            RecipeStep::OsSetting(step) => &step.$field,
            RecipeStep::Pkg(step) => &step.$field,
            RecipeStep::Installer(step) => &step.$field,
            RecipeStep::Service(step) => &step.$field,
            RecipeStep::Probe(step) => &step.$field,
            RecipeStep::HttpCheck(step) => &step.$field,
            RecipeStep::Benchmark(step) => &step.$field,
            RecipeStep::Ask(step) => &step.$field,
            RecipeStep::Wait(step) => &step.$field,
            RecipeStep::Reboot(step) => &step.$field,
        }
    };
}

impl RecipeStep {
    /// The step's id, unique in its variant.
    pub fn id(&self) -> &str {
        every_step!(self, id)
    }

    /// Whether the recipe states that the step cannot be undone. `None`: it does not say.
    pub fn irreversible(&self) -> Option<bool> {
        *every_step!(self, irreversible)
    }

    /// The step's note for a person, when it has one.
    pub fn note(&self) -> Option<&str> {
        every_step!(self, note).as_deref()
    }

    /// Why the step needs an administrator, as the recipe states it: a reason id. `None`: the
    /// recipe does not say.
    pub fn why_elevated(&self) -> Option<&KbRef> {
        every_step!(self, why_elevated).as_ref()
    }

    /// The step's kind, in F01's vocabulary.
    pub const fn kind(&self) -> StepKind {
        match self {
            Self::Fetch(_) => StepKind::Fetch,
            Self::Unpack(_) => StepKind::Unpack,
            Self::Link(_) => StepKind::Link,
            Self::PyEnv(_) => StepKind::PyEnv,
            Self::Container(_) => StepKind::Container,
            Self::Run(_) => StepKind::Run,
            Self::WriteFile(_) => StepKind::WriteFile,
            Self::OsSetting(_) => StepKind::OsSetting,
            Self::Pkg(_) => StepKind::Pkg,
            Self::Installer(_) => StepKind::Installer,
            Self::Service(_) => StepKind::Service,
            Self::Probe(_) => StepKind::Probe,
            Self::HttpCheck(_) => StepKind::HttpCheck,
            Self::Benchmark(_) => StepKind::Benchmark,
            Self::Ask(_) => StepKind::Ask,
            Self::Wait(_) => StepKind::Wait,
            Self::Reboot(_) => StepKind::Reboot,
        }
    }
}

/// Declares one step kind's closed object: the three fields every step has, then its own.
macro_rules! step {
    (
        $(#[$meta:meta])*
        $name:ident { $($(#[$field_meta:meta])* $field:ident: $type:ty,)* }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $name {
            /// The step's id, unique in its variant.
            pub id: String,
            /// Whether the recipe states that the step cannot be undone. Absent: it does not
            /// say, which is not "it can".
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub irreversible: Option<bool>,
            /// A line for a person. Absent: none was written.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub note: Option<String>,
            /// Why the step needs an administrator and no way without one fits: a reason of the
            /// release's `agent/reasons.yaml`, `reason.<slug>` (spec F04, D-F04-140). Absent:
            /// the recipe does not say.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub why_elevated: Option<KbRef>,
            $($(#[$field_meta])* pub $field: $type,)*
        }
    };
}

step! {
    /// `fetch`: an artifact id, and nothing else.
    FetchStep {
        /// The artifact to fetch.
        artifact: ArtifactRef,
    }
}

step! {
    /// `unpack`: an artifact into a new folder, whole or not at all.
    UnpackStep {
        /// The archive, already fetched.
        artifact: ArtifactRef,
        /// Further archives, already fetched, unpacked into the same folder after `artifact`,
        /// in this order, as one unpack (spec F04, D-F04-106). Empty: there are none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        also: Vec<ArtifactRef>,
        /// With `also`: a folder at or under `dest` that each further archive's one folder is
        /// unpacked into, the folder's own name dropped (spec F04, D-F04-120). Absent: every
        /// archive is unpacked as it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        also_into: Option<FirePath>,
        /// Archives, already fetched, unpacked into the same folder after `artifact` and `also`,
        /// in this order, as the same one unpack: a file of one that has exactly the name of a
        /// file already written takes its place (spec F04, D-F04-170; the knowledge base's
        /// `KR-FREQ-1`). Empty: there are none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        over: Vec<ArtifactRef>,
        /// `artifact` holds exactly one folder at its top and nothing beside it, and that
        /// folder's own name is dropped (spec F04, D-F04-171; `KR-FREQ-2`). Absent: the archive
        /// is unpacked as it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drop_top_folder: Option<True>,
        /// The folder it becomes.
        dest: FirePath,
    }
}

step! {
    /// `link`: reference a model file found on the machine.
    LinkStep {
        /// The parameter that names the file.
        source: ParamRef,
        /// The parameter that names where the reference goes.
        into: ParamRef,
    }
}

step! {
    /// `py_env`: a Python environment from a hash-locked list.
    PyEnvStep {
        /// The environment's name.
        env: String,
        /// The Python version.
        python: String,
        /// The lock file's pin.
        lock: ArtifactRef,
        /// The pin of the tool that builds the environment.
        tool: ArtifactRef,
        /// The pinned archive of a self-contained interpreter the environment is built on (spec
        /// F04, D-F04-174; the knowledge base's `KR-FREQ-5`). Stated exactly when
        /// `interpreter_bin` is. Absent: the tool makes the interpreter itself.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        interpreter: Option<ArtifactRef>,
        /// With `interpreter`: the interpreter's program inside that archive, relative to the
        /// environment's folder.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        interpreter_bin: Option<FolderPath>,
        /// The folder it is built in. Absent: the recipe leaves the place to Fire.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dest: Option<FirePath>,
    }
}

step! {
    /// `container`: run a pinned image.
    ContainerStep {
        /// The image's pin.
        image: ArtifactRef,
        /// How it is run.
        run: ContainerRun,
        /// What the program must do to count as having worked. Absent: nothing is compared.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<RunExpect>,
    }
}

/// Whether a container sees the graphics cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContainerGpus {
    /// None of them.
    None,
    /// All of them.
    All,
}

/// A device node a container may be given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContainerDevice {
    /// The direct-rendering device nodes.
    Dri,
    /// The compute device node of one card vendor's driver.
    Kfd,
}

/// A port on the host: a number, or the parameter that holds one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum HostPort {
    /// A fixed port, 1 to 65535.
    Number(u16),
    /// A parameter of type `ref: port`.
    Param(ParamRef),
}

/// One published port of a container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContainerPort {
    /// The port on the host.
    pub host: HostPort,
    /// The port inside the container, 1 to 65535.
    pub container: u16,
}

/// One folder of Fire's given to a container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContainerVolume {
    /// The folder under Fire's roots.
    pub source: FirePath,
    /// Where it appears inside the container: an absolute path there.
    pub target: String,
    /// Whether the container may only read it. Absent: the recipe does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only: Option<bool>,
}

/// How a container is run. Every field is optional in the schema; absent means the recipe
/// does not state it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContainerRun {
    /// The arguments. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<ArgvItem>,
    /// Whether it sees the graphics cards. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpus: Option<ContainerGpus>,
    /// Whether the container is removed when it ends. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove: Option<bool>,
    /// The published ports. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<ContainerPort>,
    /// The folders it is given. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<ContainerVolume>,
    /// The device nodes it is given. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<ContainerDevice>,
    /// The environment values it is started with. Empty: none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: Env,
}

step! {
    /// `run`: a program from a pinned archive, started as an array, watched, and bounded.
    RunStep {
        /// The program: a file an unpack manifest lists as executable.
        bin: FirePath,
        /// The arguments. Empty: none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<ArgvItem>,
        /// Environment values added to the launcher's own. Empty: none.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        env: Env,
        /// How long the program may run, in seconds. Absent: the recipe states no bound, and
        /// Fire applies its own; never "no bound".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_s: Option<u32>,
        /// What the program must do to count as having worked. Absent: nothing is compared.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<RunExpect>,
        /// The folder the step's working folder becomes when the program ends as `expect` says
        /// (spec F04, D-F04-176; the knowledge base's `KR-FREQ-7`). Absent: the working folder
        /// goes with the step.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep_as: Option<FirePath>,
    }
}

/// How one named search over a program's captured output is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaptureType {
    /// How often the pattern matches.
    Count,
    /// The first match.
    First,
    /// Whether it matches at all.
    Present,
}

/// One named search over a program's captured output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    /// The pattern, for the bounded matcher.
    pub matches: String,
    /// How the search is read.
    #[serde(rename = "type")]
    pub kind: CaptureType,
}

/// A value written out to compare with: text, a number or a boolean.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Written {
    /// A boolean.
    Bool(bool),
    /// A number, with every digit it was written with.
    Number(Number),
    /// Text.
    Text(String),
}

/// One comparison of one captured value with a literal. Exactly one of the operators is
/// stated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunAssert {
    /// The name of a capture of this same step.
    pub captured: String,
    /// The value it must equal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eq: Option<Written>,
    /// It must be at least this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gte: Option<Number>,
    /// It must be more than this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gt: Option<Number>,
    /// It must be at most this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lte: Option<Number>,
    /// It must be less than this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lt: Option<Number>,
}

/// What a program must do to count as having worked.
///
/// A captured value is compared here, in the step that captured it, and written down. It is
/// **never substituted**: no later step, argument, path or file can name it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunExpect {
    /// The exit code the program must end with.
    pub exit: i64,
    /// Named searches over the captured output. Empty: none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub capture: BTreeMap<String, Capture>,
    /// One comparison of one captured value. Absent: none is made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assert: Option<RunAssert>,
}

/// What a written file is, so that a value is encoded for that format and can never become a
/// second key or a second line. Stated, never guessed from the template's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileFormat {
    /// JSON.
    Json,
    /// YAML.
    Yaml,
    /// TOML.
    Toml,
    /// An INI file.
    Ini,
    /// Lines of `NAME=value`.
    Env,
    /// Plain text: nothing is encoded, so only values that need no encoding are taken.
    Text,
}

/// A value for a template's placeholder that is the step's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TemplateValue {
    /// A boolean.
    Bool(bool),
    /// A whole number.
    Int(i64),
    /// One whole value: a literal, or one parameter.
    Value(Value),
}

/// A configuration file outside Fire's roots, by the id under which the subject's article
/// declares it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfigDest {
    /// The id of a configuration path the subject's article declares.
    pub config: String,
}

/// Where a `write_file` step writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum WriteDest {
    /// A path under Fire's roots (class S1).
    Path(FirePath),
    /// A configuration path the subject's article declares (class S2).
    Config(ConfigDest),
}

step! {
    /// `write_file`: one file from a template shipped in the release.
    WriteFileStep {
        /// The template: a file of the release, by its path there.
        template: String,
        /// What the file is.
        format: FileFormat,
        /// Values for the template's placeholders that are this step's own. Empty: every
        /// placeholder is a parameter of the recipe.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        params: BTreeMap<String, TemplateValue>,
        /// Where the file is written.
        dest: WriteDest,
    }
}

/// The kinds of operating-system setting a recipe may change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OsSetting {
    /// An environment variable of the user.
    UserEnv,
    /// A drop-in file of the system's service manager.
    SystemdDropin,
    /// A kernel parameter.
    Sysctl,
    /// An option of a kernel module.
    KernelModuleOption,
    /// A parameter of the boot loader.
    BootParam,
    /// Membership of a group.
    GroupMember,
    /// A value of the registry.
    RegistryValue,
    /// An environment variable of the session's service manager.
    LaunchdEnv,
    /// The power plan.
    PowerPlan,
    /// Whether the account's own services keep running after it signs out: the service
    /// manager's "linger" (Linux; spec F04, D-F04-101, D-F04-142).
    #[serde(rename = "linger")]
    Lingering,
}

/// The half of the registry a value is under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RegistryHive {
    /// The user's own.
    Hkcu,
    /// The machine's.
    Hklm,
}

/// The value a setting is given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SettingValue {
    /// A boolean.
    Bool(bool),
    /// A whole number.
    Int(i64),
    /// Text.
    Text(String),
}

step! {
    /// `os_setting`: one setting of the operating system.
    OsSettingStep {
        /// The kind of setting.
        setting: OsSetting,
        /// Which setting.
        key: String,
        /// The value it is given. Absent: the recipe states none, which is not an empty value.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<SettingValue>,
        /// For `registry_value`: the hive. Absent for every other kind.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hive: Option<RegistryHive>,
    }
}

/// The package managers a recipe may name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PkgManager {
    /// The package manager of the Debian family.
    Apt,
    /// The package manager of the Fedora family.
    Dnf,
    /// The package manager of the Arch family.
    Pacman,
    /// The package manager of the SUSE family.
    Zypper,
    /// A package manager for macOS.
    Brew,
    /// The package manager of Windows.
    Winget,
}

/// One package at one version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Package {
    /// The package's name.
    pub name: String,
    /// The exact version.
    pub version: String,
}

step! {
    /// `pkg`: pinned packages through the system's package manager.
    PkgStep {
        /// The package manager.
        manager: PkgManager,
        /// The packages, at least one.
        packages: Vec<Package>,
        /// The pin of a repository key the packages need. Absent: none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo: Option<ArtifactRef>,
    }
}

/// What an installer's exit codes mean.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExitCodes {
    /// The codes that mean it worked. At least one.
    pub ok: Vec<i64>,
    /// The codes that mean it worked and the machine has to be restarted. Empty: none stated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reboot_required: Vec<i64>,
    /// The codes after which trying again may work. Empty: none stated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retry: Vec<i64>,
}

step! {
    /// `installer`: run a pinned installer.
    InstallerStep {
        /// The installer's pin.
        artifact: ArtifactRef,
        /// The arguments. Empty: none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        args: Vec<ArgvItem>,
        /// What its exit codes mean.
        exit_codes: ExitCodes,
    }
}

/// What a `service` step does, and what an undo record's inverse does to an instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ServiceOp {
    /// Make a new instance of a definition.
    Register,
    /// Start an instance's process.
    Start,
    /// Stop it.
    Stop,
    /// Stop it and start it again.
    Restart,
    /// Remove a stopped instance.
    Unregister,
}

step! {
    /// `service`: this step names a **definition**; the instance is what registering makes.
    ServiceStep {
        /// The operation.
        op: ServiceOp,
        /// The service definition, by the knowledge base's slug. Later steps of the same run
        /// that name the definition mean the instance this run registered for the slot.
        service: KbRef,
    }
}

/// The part of the machine profile a `probe` step reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProbeFacet {
    /// The operating system.
    Os,
    /// The processor.
    Cpu,
    /// System memory.
    Memory,
    /// The graphics cards.
    Gpus,
    /// The volumes.
    Storage,
    /// Power.
    Power,
    /// The network.
    Network,
    /// The engines found on the machine.
    Engines,
    /// The model stores found on the machine.
    ModelStores,
    /// The probe's own measurements.
    Measurements,
}

step! {
    /// `probe`: a condition over the facts as they are now.
    ProbeStep {
        /// The part of the profile that is read again.
        facet: ProbeFacet,
        /// The condition that must hold.
        expect: Predicate,
    }
}

/// The methods a check may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    /// Read.
    Get,
    /// Read the headers only.
    Head,
    /// Send a body.
    Post,
}

/// An artifact sent as one part of a multipart body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MultipartArtifact {
    /// The artifact whose stored file is sent.
    pub artifact: ArtifactRef,
}

/// A text file of the release sent as one plain field of a multipart body (spec F04,
/// D-F04-167; the knowledge base's D-K07-41).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MultipartText {
    /// The file, by its path in the release, as `body_ref` names one. Its bytes are the field's
    /// value as they are: nothing is substituted in them, and a brace is a brace.
    pub text_ref: String,
}

/// One part of a multipart body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum MultipartValue {
    /// The stored file of an artifact.
    Artifact(MultipartArtifact),
    /// The text of a file of the release, as a plain field.
    Text(MultipartText),
    /// A value written out.
    Written(Written),
}

/// The request of an `http_check` step. It is made only to a service this Fire supervises, on
/// the loopback address and the port Fire holds for it; no host can be written here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HttpRequest {
    /// The method.
    pub method: HttpMethod,
    /// The path and query, starting with `/`.
    pub path: String,
    /// The body: a file of the release, by its path there. Absent: the request has no such
    /// body. Never stated together with `multipart`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_ref: Option<String>,
    /// A multipart body, by part name. Absent: the request has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multipart: Option<BTreeMap<String, MultipartValue>>,
}

/// The value an answer must hold: a number, a boolean, or one whole value — a literal, or
/// exactly one parameter, so that a recipe can read back a value it applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum JsonEq {
    /// A boolean.
    Bool(bool),
    /// A number, with every digit it was written with.
    Number(Number),
    /// A literal, or one parameter.
    Value(Value),
}

/// A bound: a number, or the parameter that holds one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Bound {
    /// A number, with every digit it was written with.
    Number(Number),
    /// A parameter.
    Param(ParamRef),
}

/// What one member of a JSON answer must be. Exactly one of the five tests is stated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JsonExpect {
    /// The member, as a dotted path with optional array positions.
    pub path: String,
    /// The member must be there and not empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub non_empty: Option<True>,
    /// The member must equal this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eq: Option<JsonEq>,
    /// The member must be at least this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gte: Option<Bound>,
    /// The member must be at most this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lte: Option<Bound>,
    /// The member, or one at `or_paths`, must be text that contains one of these words, both
    /// compared without regard to letter case (spec F04, D-F04-118). Literal words, one to eight.
    /// Empty: not this test.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contains_any: Vec<String>,
    /// Further members `contains_any` reads after `path`, one to four; stated only with it.
    /// Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub or_paths: Vec<String>,
}

/// Whether `text` holds one of `words`, both lower-cased as Unicode lower-cases them: the one
/// comparison of a `contains_any` test, for a run's check and a service's probe alike (spec
/// F04, D-F04-118). An empty word holds nothing.
pub fn holds_a_word(text: &str, words: &[String]) -> bool {
    let text = text.to_lowercase();
    words
        .iter()
        .filter(|word| !word.is_empty())
        .any(|word| text.contains(&word.to_lowercase()))
}

/// What an answer must be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HttpExpect {
    /// The status the answer must have, 100 to 599.
    pub status: u16,
    /// What one member of its JSON body must be. Absent: the body is not looked at as JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json: Option<JsonExpect>,
    /// What an answer that is not JSON must be: its content type and its least length. Never
    /// stated together with `json`. Absent: the body is not looked at so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<BodyExpect>,
}

/// What an answer that is not JSON must be — audio, an image (the knowledge base's K07,
/// D-K07-15).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BodyExpect {
    /// Its content type, compared on type and subtype: `audio/wav`.
    pub content_type: String,
    /// Its least length, in bytes. At least 1.
    pub min_bytes: u64,
}

step! {
    /// `http_check`: one request to a supervised service, and what its answer must be.
    HttpCheckStep {
        /// The service definition whose instance is asked.
        service: KbRef,
        /// The request.
        request: HttpRequest,
        /// What the answer must be.
        expect: HttpExpect,
    }
}

/// One comparison of one metric a benchmark measured. `metric` and exactly one bound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BenchExpect {
    /// The metric's name, as the result row spells it.
    pub metric: String,
    /// It must be at least this, in the metric's own unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gte: Option<Number>,
    /// It must be at most this, in the metric's own unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lte: Option<Number>,
}

step! {
    /// `benchmark`: a benchmark profile of the release, run against a service.
    BenchmarkStep {
        /// The service definition whose instance is measured.
        service: KbRef,
        /// The benchmark profile, `bench.<slug>`.
        profile: KbRef,
        /// One comparison of one metric. Absent: the rows are written and nothing is compared.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<BenchExpect>,
    }
}

step! {
    /// `ask`: a prepared question for the user.
    AskStep {
        /// The question, `question.<slug>`.
        question: KbRef,
        /// The answers offered, one to five. Empty: the recipe states none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        options: Vec<String>,
    }
}

step! {
    /// `wait`: until a condition holds, or the time is up.
    WaitStep {
        /// The condition waited for.
        until: Predicate,
        /// How long to wait, in seconds.
        timeout_s: u32,
    }
}

step! {
    /// `reboot`: restart the machine.
    RebootStep {
        /// Why, `reason.<slug>`.
        reason: KbRef,
        /// What the run waits for before it goes on. Absent: a new boot.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<RebootUntil>,
    }
}

/// What a run that waits for a restart waits for (spec F04, D-F04-84, D-F04-140).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RebootUntil {
    /// The machine has started again.
    Boot,
    /// The person has signed in again.
    SignIn,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Spec F01: a parameter that is a part of the model, and an answer that is not
    /// JSON, read as the knowledge base's K07 writes them and back.
    #[test]
    fn a_model_part_and_an_answer_that_is_not_json_read_and_write_back() {
        let source = json!({ "type": "ref", "ref": "model_part", "part": "vae", "from": "plan" });
        let param: RecipeParam = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(param.reference, Some(RefKind::ModelPart));
        assert_eq!(param.part.as_deref(), Some("vae"));
        assert_eq!(serde_json::to_value(&param).unwrap(), source);

        let source =
            json!({ "status": 200, "body": { "content_type": "audio/wav", "min_bytes": 44 } });
        let expect: HttpExpect = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(
            expect.body,
            Some(BodyExpect {
                content_type: "audio/wav".to_owned(),
                min_bytes: 44
            })
        );
        assert_eq!(serde_json::to_value(&expect).unwrap(), source);
    }

    /// Spec F01, D-F01-56 and A-F01-33: every member of the first batch reads as the knowledge
    /// base's schema writes it and writes back to the same document, and an unknown member
    /// beside one is still refused.
    #[test]
    fn the_first_batch_of_shapes_reads_and_writes_back() {
        fn round_trip<T: serde::de::DeserializeOwned + Serialize>(source: &serde_json::Value) -> T {
            let read: T = serde_json::from_value(source.clone()).unwrap();
            assert_eq!(&serde_json::to_value(&read).unwrap(), source);
            read
        }
        fn refused<T: serde::de::DeserializeOwned>(source: serde_json::Value) -> bool {
            serde_json::from_value::<T>(source).is_err()
        }

        // An unpack laid over another, with its top folder dropped.
        let source = json!({
            "id": "unpack", "kind": "unpack", "artifact": "example.main", "also": ["example.runtime"],
            "over": ["example.cards"], "drop_top_folder": true, "dest": "{engine_dir}"
        });
        let RecipeStep::Unpack(unpack) = round_trip::<RecipeStep>(&source) else {
            panic!("an unpack step");
        };
        assert_eq!(
            unpack.over,
            vec!["example.cards".parse::<ArtifactRef>().unwrap()]
        );
        assert_eq!(unpack.drop_top_folder, Some(True));
        let mut said_no = source.clone();
        said_no["drop_top_folder"] = json!(false);
        assert!(refused::<RecipeStep>(said_no));
        let mut unknown = source;
        unknown["over_into"] = json!("{engine_dir}/lib");
        assert!(refused::<RecipeStep>(unknown));

        // A literal followed by one reference, in an argument array and in an environment.
        let source = json!({
            "id": "import", "kind": "run", "bin": "{engine_dir}/example",
            "args": ["--from", "{model}", { "prefix": "--workers=", "ref": "{workers}" },
                     { "if": "loud", "then": "--loud" }],
            "env": { "EXAMPLE_ADDRESS": { "prefix": "127.0.0.1:", "ref": "{port}" }, "EXAMPLE_MODE": "plain" },
            "expect": { "exit": 0 },
            "keep_as": "models/derived/{kept}"
        });
        let RecipeStep::Run(run) = round_trip::<RecipeStep>(&source) else {
            panic!("a run step");
        };
        let ArgvItem::Prefixed(prefixed) = &run.args[2] else {
            panic!("a prefixed element: {:?}", run.args[2]);
        };
        assert_eq!(
            (prefixed.prefix.as_str(), prefixed.reference.name()),
            ("--workers=", "workers")
        );
        assert!(matches!(run.args[3], ArgvItem::If(_)));
        assert_eq!(
            run.env["EXAMPLE_ADDRESS"].reference().map(ParamRef::name),
            Some("port")
        );
        assert!(run.env["EXAMPLE_ADDRESS"].whole().is_none());
        assert!(run.env["EXAMPLE_MODE"].whole().is_some());
        assert_eq!(
            run.keep_as.as_ref().map(FirePath::as_str),
            Some("models/derived/{kept}")
        );
        // Not a template: nothing after the reference, no second reference, no brace, no space.
        for element in [
            json!({ "prefix": "--workers=", "ref": "{workers}", "suffix": "x" }),
            json!({ "prefix": "--workers=" }),
            json!({ "ref": "{workers}" }),
            json!({ "prefix": "--workers=", "ref": "workers" }),
            json!({ "prefix": "--workers=", "ref": "{a}{b}" }),
            json!({ "prefix": "--a={b}", "ref": "{workers}" }),
            json!({ "prefix": "--a b=", "ref": "{workers}" }),
            json!({ "prefix": "", "ref": "{workers}" }),
            json!({ "prefix": "x".repeat(65), "ref": "{workers}" }),
        ] {
            assert!(refused::<ArgvItem>(element.clone()), "{element}");
            assert!(refused::<EnvValue>(element.clone()), "{element}");
        }
        assert!("x".repeat(64).parse::<Prefix>().is_ok());

        // An environment on a pinned interpreter.
        let source = json!({
            "id": "env", "kind": "py_env", "env": "example", "python": "3.12",
            "lock": "example.lock", "tool": "example.tool",
            "interpreter": "example.interpreter", "interpreter_bin": "python/bin/python3.12"
        });
        let RecipeStep::PyEnv(py_env) = round_trip::<RecipeStep>(&source) else {
            panic!("a py_env step");
        };
        assert_eq!(
            py_env.interpreter_bin.as_ref().map(FolderPath::as_str),
            Some("python/bin/python3.12")
        );

        // The folder of a model, as a parameter; and a variant's guards.
        let source = json!({ "type": "ref", "ref": "model_folder", "from": "plan" });
        assert_eq!(
            round_trip::<RecipeParam>(&source).reference,
            Some(RefKind::ModelFolder)
        );
        let mut recipe = example();
        recipe["variants"][0]["guards"] = json!(["fix.example-problem"]);
        let read = round_trip::<Recipe>(&recipe);
        assert_eq!(
            read.variants[0].guards,
            vec![KbRef::from("fix.example-problem")]
        );
    }

    /// A path inside a folder Fire made can neither leave it nor name a hidden file, and holds
    /// no reference (the schema's `folder_path`).
    #[test]
    fn a_folder_path_stays_inside_its_folder() {
        for accepted in [
            "config.json",
            "weights/model-00001-of-00002.safetensors",
            "text_encoder/model.safetensors",
            "_internal/a b.txt",
            "python/bin/python3.12",
        ] {
            let path: FolderPath = accepted.parse().unwrap();
            assert_eq!(path.as_str(), accepted);
            assert_eq!(path.to_string(), accepted);
        }
        assert_eq!(
            "a/b/c"
                .parse::<FolderPath>()
                .unwrap()
                .components()
                .collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        for refused in [
            "",
            "/config.json",
            "../config.json",
            "a/../b",
            "a//b",
            "a/",
            ".hidden",
            "a/.hidden",
            "-dash",
            " space",
            "a\\b",
            "C:/a",
            "{dir}/a",
            "a/{name}",
            "a?b",
        ] {
            assert_eq!(
                refused.parse::<FolderPath>(),
                Err(ShapeError::NotAFolderPath(refused.to_owned())),
                "{refused}"
            );
        }
        assert!("a".repeat(256).parse::<FolderPath>().is_ok());
        assert!("a".repeat(257).parse::<FolderPath>().is_err());
    }

    /// A recipe with one step of each kind a first path uses, written with neutral names.
    fn example() -> serde_json::Value {
        json!({
            "schema": "ever-fire/recipe@1",
            "id": "engine.example/install",
            "subject": "engine.example",
            "verb": "install",
            "summary": "Unpack the pinned build and prove it starts.",
            "params": {
                "engine_dir": {
                    "type": "ref", "ref": "fire_path",
                    "default": "engines/example/{pin.build}", "from": "plan"
                },
                "threads": {
                    "type": "int", "range": { "min": 1, "max": 512 },
                    "from": "profile", "fact": "cpu.cores.performance"
                },
                "verbose": { "type": "bool", "default": false, "from": "user" }
            },
            "variants": [{
                "id": "any",
                "when": { "fact": "os.family", "eq": "windows" },
                "priority": 50,
                "provenance": {
                    "status": "derived",
                    "derived_from": [{ "url": "https://example.org/readme", "read": "2026-11-14" }]
                },
                "steps": [
                    { "id": "get", "kind": "fetch", "artifact": "example.b1.win-x64" },
                    { "id": "unpack", "kind": "unpack", "artifact": "example.b1.win-x64",
                      "dest": "{engine_dir}" }
                ],
                "verify": [{
                    "id": "version", "kind": "run", "bin": "{engine_dir}/example.exe",
                    "args": ["--about", { "if": "verbose", "then": "--chatty" }, "{threads}"],
                    "expect": { "exit": 0 }
                }],
                "on_failure": {
                    "version": [
                        { "alt": "fewer", "do": "retry", "with": { "threads": "half" } },
                        { "alt": "stop", "do": "abort" }
                    ]
                },
                "rollback": "auto"
            }]
        })
    }

    #[test]
    fn a_recipe_round_trips_and_names_its_parts() {
        let recipe: Recipe = serde_json::from_value(example()).unwrap();
        assert_eq!(recipe.verb, Verb::Install);
        assert_eq!(recipe.params["threads"].kind, ParamType::Int);
        assert_eq!(
            recipe.params["engine_dir"].reference,
            Some(RefKind::FirePath)
        );
        // An absent default is absent: it is not `false`, nought or an empty string.
        assert_eq!(recipe.params["threads"].default, None);
        assert_eq!(
            recipe.params["verbose"].default,
            Some(ParamDefault::Bool(false))
        );

        let variant = &recipe.variants[0];
        assert_eq!(variant.rollback, Rollback::Auto);
        assert_eq!(variant.steps[1].kind(), StepKind::Unpack);
        assert_eq!(variant.steps[1].id(), "unpack");
        assert_eq!(variant.steps[1].irreversible(), None);
        let RecipeStep::Run(run) = &variant.verify[0] else {
            panic!("the verify step is a run");
        };
        assert_eq!(run.timeout_s, None);
        assert!(
            matches!(&run.args[0], ArgvItem::Value(Value::Literal(text)) if text.as_str() == "--about")
        );
        assert!(matches!(&run.args[1], ArgvItem::If(found) if found.condition == "verbose"));
        assert!(
            matches!(&run.args[2], ArgvItem::Value(Value::Ref(found)) if found.name() == "threads")
        );
        assert_eq!(variant.on_failure["version"][0].action, AltDo::Retry);

        assert_eq!(serde_json::to_value(&recipe).unwrap(), example());
    }

    #[test]
    fn unknown_field_is_refused() {
        // At every level: the recipe, a parameter, a variant, a step, a nested object.
        let places: [&[&str]; 5] = [
            &[],
            &["params", "threads"],
            &["variants", "0"],
            &["variants", "0", "steps", "0"],
            &["variants", "0", "verify", "0", "expect"],
        ];
        for place in places {
            let mut source = example();
            let mut at = &mut source;
            for key in place {
                at = match key.parse::<usize>() {
                    Ok(index) => &mut at[index],
                    Err(_) => &mut at[*key],
                };
            }
            at.as_object_mut()
                .unwrap()
                .insert("something_new".to_owned(), json!(1));
            assert!(
                serde_json::from_value::<Recipe>(source).is_err(),
                "an unknown field at {place:?} was accepted"
            );
        }
    }

    #[test]
    fn a_missing_required_field_and_an_unknown_member_are_refused() {
        for missing in ["schema", "id", "subject", "verb", "summary", "variants"] {
            let mut source = example();
            source.as_object_mut().unwrap().remove(missing);
            assert!(
                serde_json::from_value::<Recipe>(source).is_err(),
                "{missing}"
            );
        }
        for (pointer, value) in [
            ("/verb", json!("repair")),
            ("/schema", json!("ever-fire/recipe@2")),
            ("/params/threads/type", json!("string")),
            ("/params/threads/from", json!("environment")),
            ("/params/engine_dir/ref", json!("url")),
            ("/variants/0/steps/0/kind", json!("shell")),
            ("/variants/0/rollback", json!("manual")),
            ("/variants/0/on_failure/version/0/do", json!("ignore")),
            ("/variants/0/provenance/status", json!("guessed")),
        ] {
            let mut source = example();
            *source.pointer_mut(pointer).unwrap() = value;
            assert!(
                serde_json::from_value::<Recipe>(source).is_err(),
                "{pointer}"
            );
        }
    }

    #[test]
    fn a_value_is_a_literal_or_one_reference_and_never_both() {
        assert_eq!(
            "{threads}".parse::<Value>().unwrap(),
            Value::Ref("{threads}".parse().unwrap())
        );
        assert!(matches!(
            "--workers".parse::<Value>().unwrap(),
            Value::Literal(_)
        ));
        // The empty literal is a value: an argument may be empty.
        assert!(matches!("".parse::<Value>().unwrap(), Value::Literal(_)));
        for mixed in [
            "--workers={threads}",
            "{a}{b}",
            "{Threads}",
            "{pin.build}",
            "a}",
            "{",
        ] {
            assert_eq!(
                mixed.parse::<Value>(),
                Err(ShapeError::MixedTemplate(mixed.to_owned())),
                "{mixed}"
            );
        }
        // And so a recipe with a mixed argument does not read.
        let mut source = example();
        source["variants"][0]["verify"][0]["args"][0] = json!("--workers={threads}");
        let error = serde_json::from_value::<Recipe>(source).unwrap_err();
        assert!(error.to_string().contains("mixes text and a reference") || error.is_data());
        // Written back, a reference is in its braces again.
        assert_eq!(
            serde_json::to_value("{threads}".parse::<Value>().unwrap()).unwrap(),
            json!("{threads}")
        );
    }

    #[test]
    fn a_fire_path_splits_into_its_parts_and_refuses_what_the_schema_refuses() {
        let path: FirePath = "{engine_dir}/bin-{pin.build}/tool.exe".parse().unwrap();
        assert_eq!(
            path.parts(),
            [
                PathPart::Param("engine_dir"),
                PathPart::Text("/bin-"),
                PathPart::Builtin(BuiltinRef::PinBuild),
                PathPart::Text("/tool.exe"),
            ]
        );
        assert_eq!(
            "engines/example".parse::<FirePath>().unwrap().parts(),
            [PathPart::Text("engines/example")]
        );
        for refused in [
            "",
            "/engines/x",
            "../x",
            "engines/../x",
            "engines/..",
            ".hidden",
            "-x",
            "C:/x",
            "engines\\x",
            "{pin.other}/x",
            "{Engine}/x",
            "engines/{",
            "engines/}x",
            "engines/x?",
        ] {
            assert!(refused.parse::<FirePath>().is_err(), "{refused}");
        }
        // A dot or two inside a name is a name, not a way out.
        assert!("engines/a..b/c".parse::<FirePath>().is_ok());
        assert!("engines/v1.2/x".parse::<FirePath>().is_ok());
    }

    #[test]
    fn an_artifact_is_an_id_or_one_parameter() {
        assert_eq!(
            "example.b1.win-x64".parse::<ArtifactRef>().unwrap(),
            ArtifactRef::Id(KbRef::from("example.b1.win-x64"))
        );
        assert!(matches!(
            "{archive}".parse::<ArtifactRef>().unwrap(),
            ArtifactRef::Param(found) if found.name() == "archive"
        ));
        assert!("example-{build}".parse::<ArtifactRef>().is_err());
    }

    #[test]
    fn rollback_is_the_word_or_a_list_of_steps() {
        let declared: Rollback = serde_json::from_value(json!([
            { "id": "stop", "kind": "service", "op": "stop", "service": "example-server" }
        ]))
        .unwrap();
        let Rollback::Steps(steps) = &declared else {
            panic!("a list is a list of steps");
        };
        assert_eq!(steps[0].kind(), StepKind::Service);
        assert_eq!(serde_json::to_value(Rollback::Auto).unwrap(), json!("auto"));
    }

    #[test]
    fn every_step_kind_of_the_vocabulary_has_one_member() {
        // One object per kind with exactly what the schema requires of it. If a kind is added
        // to F01's vocabulary and not here, this stops compiling at `kind()`; if a required
        // field is added to a member and not here, the member below stops reading.
        let steps = json!([
            { "id": "a", "kind": "fetch", "artifact": "x" },
            { "id": "b", "kind": "unpack", "artifact": "x", "dest": "engines/x" },
            { "id": "c", "kind": "link", "source": "{file}", "into": "{store}" },
            { "id": "d", "kind": "py_env", "env": "main", "python": "3.12", "lock": "x.lock", "tool": "x.tool" },
            { "id": "e", "kind": "container", "image": "x.image", "run": {} },
            { "id": "f", "kind": "run", "bin": "engines/x/tool" },
            { "id": "g", "kind": "write_file", "template": "files/x.tmpl", "format": "json", "dest": { "config": "main" } },
            { "id": "h", "kind": "os_setting", "setting": "user_env", "key": "EXAMPLE_HOME" },
            { "id": "i", "kind": "pkg", "manager": "apt", "packages": [{ "name": "x", "version": "1" }] },
            { "id": "j", "kind": "installer", "artifact": "x.installer", "exit_codes": { "ok": [0] } },
            { "id": "k", "kind": "service", "op": "register", "service": "example-server" },
            { "id": "l", "kind": "probe", "facet": "gpus", "expect": { "fact": "os.family", "eq": "linux" } },
            { "id": "m", "kind": "http_check", "service": "example-server",
              "request": { "method": "GET", "path": "/health" }, "expect": { "status": 200 } },
            { "id": "n", "kind": "benchmark", "service": "example-server", "profile": "bench.text-default" },
            { "id": "o", "kind": "ask", "question": "question.example" },
            { "id": "p", "kind": "wait", "until": { "fact": "os.family", "eq": "linux" }, "timeout_s": 30 },
            { "id": "q", "kind": "reboot", "reason": "reason.example" }
        ]);
        let read: Vec<RecipeStep> = serde_json::from_value(steps.clone()).unwrap();
        assert_eq!(read.len(), 17);
        let kinds: std::collections::BTreeSet<String> = read
            .iter()
            .map(|step| {
                serde_json::to_value(step.kind())
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(kinds.len(), 17, "one member per kind");
        // Nothing optional is written back as a nought, an empty list or a null.
        assert_eq!(serde_json::to_value(&read).unwrap(), steps);
    }

    #[test]
    fn an_expectation_keeps_a_number_as_it_was_written_and_reads_back_a_parameter() {
        let expect: HttpExpect = serde_json::from_value(json!({
            "status": 200, "json": { "path": "settings.n_ctx", "gte": "{context}" }
        }))
        .unwrap();
        assert!(matches!(
            expect.json.as_ref().unwrap().gte,
            Some(Bound::Param(ref found)) if found.name() == "context"
        ));
        let exact: JsonExpect =
            serde_json::from_value(json!({ "path": "total", "eq": "{sequences}" })).unwrap();
        assert!(matches!(exact.eq, Some(JsonEq::Value(Value::Ref(_)))));
        let number: JsonExpect =
            serde_json::from_value(json!({ "path": "usage.tokens", "gte": 1 })).unwrap();
        assert_eq!(
            serde_json::to_value(&number).unwrap(),
            json!({ "path": "usage.tokens", "gte": 1 })
        );
        // `non_empty` may say yes or be absent; `false` is not a way to say "may be empty".
        assert!(
            serde_json::from_value::<JsonExpect>(json!({ "path": "x", "non_empty": false }))
                .is_err()
        );
    }
}
