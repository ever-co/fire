// SPDX-License-Identifier: Apache-2.0
//! The knowledge base's one condition form (spec F03, D-F03-25; KB design §3.3).
//!
//! A predicate is **data**. There is no expression language, no arithmetic and no string that is
//! ever compiled into code: either a combinator (`all`, `any`, `not`) or one fact term with
//! exactly one operator. The grammar is enforced here, when a bundle is loaded, so an ill-formed
//! condition is a refusal at that moment and never a surprise during a run.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

/// The roots a fact path may start with, and whether the root takes a selector.
const ROOTS: [&str; 10] = [
    "os",
    "cpu",
    "memory",
    "power",
    "network",
    "summary",
    "plan",
    "installed",
    // What the machine was doing while a measurement ran: `load.cpu_other_percent`,
    // `load.memory_available_bytes`. It exists only then. The grammar accepts it everywhere,
    // because the grammar describes shapes rather than places; the knowledge base's own
    // validator accepts it only in the `require` of a benchmark profile, and anywhere else
    // the fact is simply not known.
    "load",
    // What the release's scan specifications found on the machine (spec F02, D-F02-83; F03,
    // D-F03-51): `found.libraries`, the ids of the shared libraries that are there.
    "found",
];

/// The selectors `gpus[…]` accepts.
///
/// `candidate` is the one card a best-device rule is being evaluated against. It is accepted by the
/// grammar everywhere, because the grammar describes shapes rather than places, and it is the
/// knowledge base's own validator that refuses it outside the `best_device` section — where it
/// would mean nothing, since the card that section chose is `gpus[best]`.
const GPU_SELECTORS: [&str; 4] = ["best", "candidate", "any", "all"];

/// The selectors `storage[…]` accepts.
const STORAGE_SELECTORS: [&str; 2] = ["model_store", "state_root"];

/// The fact path's shape, as both repositories' schemas state it.
///
/// [`FactPath::check`] is the implementation; this is the same rule for a JSON Schema reader and
/// for the cross-repository contract test (spec F03, D-F03-24).
pub const FACT_PATH_PATTERN: &str = r"^(os|cpu|memory|power|network|summary|plan|installed|load|found|gpus\[(best|candidate|any|all)\]|storage\[(model_store|state_root)\])(\.[a-z0-9_]+)*$";

/// A string that is not a valid fact path.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not a fact path (see KB design §3.3): {0}")]
pub struct FactPathError(String);

/// A path into the machine profile, the plan, what is installed, or the load a measurement ran
/// under.
///
/// `os.family`, `gpus[best].driver.version`, `storage[model_store].seq_read_mbps`,
/// `summary.tags`, `plan.intent`, `installed.engines`, `load.cpu_other_percent`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FactPath(String);

impl FactPath {
    /// The path as it is written.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The root, with its selector if it has one (`os`, `gpus[best]`).
    pub fn root(&self) -> &str {
        self.0.split('.').next().unwrap_or(&self.0)
    }

    /// The path's segments after the root.
    pub fn segments(&self) -> impl Iterator<Item = &str> {
        self.0.split('.').skip(1)
    }

    fn check(text: &str) -> bool {
        if text.is_empty() || text.len() > 128 {
            return false;
        }
        let mut parts = text.split('.');
        let Some(root) = parts.next() else {
            return false;
        };
        let root_ok = ROOTS.contains(&root)
            || selector(root, "gpus").is_some_and(|s| GPU_SELECTORS.contains(&s))
            || selector(root, "storage").is_some_and(|s| STORAGE_SELECTORS.contains(&s));
        root_ok
            && parts.all(|segment| {
                !segment.is_empty()
                    && segment
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            })
    }
}

/// `gpus[best]` → `Some("best")`, for the named root.
fn selector<'a>(text: &'a str, root: &str) -> Option<&'a str> {
    text.strip_prefix(root)?
        .strip_prefix('[')?
        .strip_suffix(']')
}

impl FromStr for FactPath {
    type Err = FactPathError;

    fn from_str(text: &str) -> Result<Self, FactPathError> {
        if Self::check(text) {
            Ok(Self(text.to_owned()))
        } else {
            Err(FactPathError(text.to_owned()))
        }
    }
}

impl fmt::Display for FactPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for FactPath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for FactPath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Cow::<'de, str>::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for FactPath {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("FactPath")
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "maxLength": 128,
            "pattern": FACT_PATH_PATTERN,
            "description": "A path into the machine profile, the plan or what is installed.",
        })
    }
}

/// A literal a term compares against.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Scalar {
    /// A string, usually an enumeration value.
    Text(String),
    /// A number.
    Number(f64),
    /// A boolean.
    Bool(bool),
}

impl fmt::Display for Scalar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => f.write_str(text),
            Self::Number(number) => write!(f, "{number}"),
            Self::Bool(value) => write!(f, "{value}"),
        }
    }
}

/// A named value the evaluator computes from its context instead of a literal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Computed {
    /// The candidate variant's total download size times this factor.
    pub artifacts_total: f64,
}

/// A literal or a computed value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ScalarOrComputed {
    /// A computed value. Listed first: it is an object, and a scalar never is.
    Computed(Computed),
    /// A literal.
    Scalar(Scalar),
}

/// A number or a computed value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum NumberOrComputed {
    /// A computed value.
    Computed(Computed),
    /// A literal number.
    Number(f64),
}

/// The one operator a fact term carries.
#[derive(Debug, Clone, PartialEq)]
pub enum Operator {
    /// Equal to.
    Eq(ScalarOrComputed),
    /// Not equal to.
    Ne(ScalarOrComputed),
    /// One of.
    In(Vec<Scalar>),
    /// The list contains this value.
    Has(Scalar),
    /// The list contains at least one of these.
    HasAny(Vec<Scalar>),
    /// The list contains all of these.
    HasAll(Vec<Scalar>),
    /// Greater than.
    Gt(NumberOrComputed),
    /// Greater than or equal to.
    Gte(NumberOrComputed),
    /// Less than.
    Lt(NumberOrComputed),
    /// Less than or equal to.
    Lte(NumberOrComputed),
    /// Version at least.
    VerGte(String),
    /// Version below.
    VerLt(String),
    /// Whether the fact is present at all.
    Exists(bool),
    /// An anchored pattern over an enumeration-like string.
    Matches(String),
}

impl Operator {
    /// The operator's key, as it is written.
    pub const fn key(&self) -> &'static str {
        match self {
            Self::Eq(_) => "eq",
            Self::Ne(_) => "ne",
            Self::In(_) => "in",
            Self::Has(_) => "has",
            Self::HasAny(_) => "has_any",
            Self::HasAll(_) => "has_all",
            Self::Gt(_) => "gt",
            Self::Gte(_) => "gte",
            Self::Lt(_) => "lt",
            Self::Lte(_) => "lte",
            Self::VerGte(_) => "ver_gte",
            Self::VerLt(_) => "ver_lt",
            Self::Exists(_) => "exists",
            Self::Matches(_) => "matches",
        }
    }

    /// Every operator key the grammar allows.
    pub const KEYS: [&'static str; 14] = [
        "eq", "ne", "in", "has", "has_any", "has_all", "gt", "gte", "lt", "lte", "ver_gte",
        "ver_lt", "exists", "matches",
    ];

    fn value(&self) -> Result<Value, serde_json::Error> {
        match self {
            Self::Eq(v) | Self::Ne(v) => serde_json::to_value(v),
            Self::In(v) | Self::HasAny(v) | Self::HasAll(v) => serde_json::to_value(v),
            Self::Has(v) => serde_json::to_value(v),
            Self::Gt(v) | Self::Gte(v) | Self::Lt(v) | Self::Lte(v) => serde_json::to_value(v),
            Self::VerGte(v) | Self::VerLt(v) | Self::Matches(v) => serde_json::to_value(v),
            Self::Exists(v) => serde_json::to_value(v),
        }
    }

    fn from_key(key: &str, value: Value) -> Result<Self, String> {
        let scalar_or_computed = |v: Value| -> Result<ScalarOrComputed, String> {
            serde_json::from_value(v)
                .map_err(|e| format!("`{key}` needs a scalar or a computed value: {e}"))
        };
        let number_or_computed = |v: Value| -> Result<NumberOrComputed, String> {
            serde_json::from_value(v)
                .map_err(|e| format!("`{key}` needs a number or a computed value: {e}"))
        };
        let list = |v: Value| -> Result<Vec<Scalar>, String> {
            let items: Vec<Scalar> = serde_json::from_value(v)
                .map_err(|e| format!("`{key}` needs a list of scalars: {e}"))?;
            if items.is_empty() {
                return Err(format!("`{key}` needs at least one value"));
            }
            Ok(items)
        };
        let scalar = |v: Value| -> Result<Scalar, String> {
            serde_json::from_value(v).map_err(|e| format!("`{key}` needs a scalar: {e}"))
        };
        let version = |v: Value| -> Result<String, String> {
            let text: String = serde_json::from_value(v)
                .map_err(|e| format!("`{key}` needs a version string: {e}"))?;
            if text.is_empty() || text.len() > 64 {
                return Err(format!("`{key}` needs a version of 1 to 64 characters"));
            }
            Ok(text)
        };
        match key {
            "eq" => Ok(Self::Eq(scalar_or_computed(value)?)),
            "ne" => Ok(Self::Ne(scalar_or_computed(value)?)),
            "in" => Ok(Self::In(list(value)?)),
            "has" => Ok(Self::Has(scalar(value)?)),
            "has_any" => Ok(Self::HasAny(list(value)?)),
            "has_all" => Ok(Self::HasAll(list(value)?)),
            "gt" => Ok(Self::Gt(number_or_computed(value)?)),
            "gte" => Ok(Self::Gte(number_or_computed(value)?)),
            "lt" => Ok(Self::Lt(number_or_computed(value)?)),
            "lte" => Ok(Self::Lte(number_or_computed(value)?)),
            "ver_gte" => Ok(Self::VerGte(version(value)?)),
            "ver_lt" => Ok(Self::VerLt(version(value)?)),
            "exists" => Ok(Self::Exists(
                value
                    .as_bool()
                    .ok_or_else(|| "`exists` needs a boolean".to_owned())?,
            )),
            "matches" => {
                let pattern = value
                    .as_str()
                    .ok_or_else(|| "`matches` needs a string".to_owned())?;
                if !pattern.starts_with('^') {
                    return Err(
                        "`matches` must be anchored: the pattern starts with `^`".to_owned()
                    );
                }
                if pattern.len() > 256 {
                    return Err("`matches` is at most 256 characters".to_owned());
                }
                Ok(Self::Matches(pattern.to_owned()))
            }
            other => Err(format!("`{other}` is not an operator of the grammar")),
        }
    }
}

/// One fact term: a path and exactly one operator.
#[derive(Debug, Clone, PartialEq)]
pub struct Term {
    /// The fact being tested.
    pub fact: FactPath,
    /// What is being tested about it.
    pub op: Operator,
}

/// A condition over the machine profile, the plan or what is installed.
#[derive(Debug, Clone, PartialEq)]
pub enum Predicate {
    /// Every one of these holds.
    All(Vec<Predicate>),
    /// At least one of these holds.
    Any(Vec<Predicate>),
    /// This does not hold.
    Not(Box<Predicate>),
    /// One fact term.
    Term(Term),
}

impl Predicate {
    /// The fact paths this predicate reads, in the order they appear.
    pub fn facts(&self) -> Vec<&FactPath> {
        let mut out = Vec::new();
        self.collect_facts(&mut out);
        out
    }

    fn collect_facts<'a>(&'a self, out: &mut Vec<&'a FactPath>) {
        match self {
            Self::All(list) | Self::Any(list) => {
                for item in list {
                    item.collect_facts(out);
                }
            }
            Self::Not(inner) => inner.collect_facts(out),
            Self::Term(term) => out.push(&term.fact),
        }
    }

    fn from_value(value: &Value) -> Result<Self, String> {
        let object = value
            .as_object()
            .ok_or_else(|| "a predicate is an object".to_owned())?;
        let combinator = ["all", "any", "not"]
            .into_iter()
            .find(|key| object.contains_key(*key));
        if let Some(key) = combinator {
            if object.len() != 1 {
                return Err(format!(
                    "`{key}` is the only key a combinator may have, and it has {}",
                    object.len()
                ));
            }
            let inner = &object[key];
            if key == "not" {
                return Ok(Self::Not(Box::new(Self::from_value(inner)?)));
            }
            let items = inner
                .as_array()
                .ok_or_else(|| format!("`{key}` is a list of predicates"))?;
            if items.is_empty() {
                return Err(format!("`{key}` needs at least one predicate"));
            }
            let list = items
                .iter()
                .map(Self::from_value)
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(if key == "all" {
                Self::All(list)
            } else {
                Self::Any(list)
            });
        }
        let fact = object.get("fact").ok_or_else(|| {
            "a predicate is `all`, `any`, `not`, or `fact` with one operator".to_owned()
        })?;
        let fact: FactPath = fact
            .as_str()
            .ok_or_else(|| "`fact` is a string".to_owned())?
            .parse()
            .map_err(|e: FactPathError| e.to_string())?;
        let operators: Vec<&String> = object.keys().filter(|key| key.as_str() != "fact").collect();
        let [key] = operators.as_slice() else {
            return Err(format!(
                "a fact term carries exactly one operator, and this one carries {}",
                operators.len()
            ));
        };
        let op = Operator::from_key(key, object[key.as_str()].clone())?;
        Ok(Self::Term(Term { fact, op }))
    }

    fn to_value(&self) -> Result<Value, serde_json::Error> {
        let mut object = Map::new();
        match self {
            Self::All(list) | Self::Any(list) => {
                let key = if matches!(self, Self::All(_)) {
                    "all"
                } else {
                    "any"
                };
                let items = list
                    .iter()
                    .map(Self::to_value)
                    .collect::<Result<Vec<_>, _>>()?;
                object.insert(key.to_owned(), Value::Array(items));
            }
            Self::Not(inner) => {
                object.insert("not".to_owned(), inner.to_value()?);
            }
            Self::Term(term) => {
                object.insert("fact".to_owned(), Value::String(term.fact.0.clone()));
                object.insert(term.op.key().to_owned(), term.op.value()?);
            }
        }
        Ok(Value::Object(object))
    }
}

impl Serialize for Predicate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_value()
            .map_err(serde::ser::Error::custom)?
            .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Predicate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(&value).map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for Predicate {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Predicate")
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let fact = generator.subschema_for::<FactPath>();
        let scalar = generator.subschema_for::<Scalar>();
        let scalar_list = generator.subschema_for::<Vec<Scalar>>();
        let scalar_or_computed = generator.subschema_for::<ScalarOrComputed>();
        let number_or_computed = generator.subschema_for::<NumberOrComputed>();
        json_schema!({
            "description": "The one closed condition form of the knowledge base: combinators all / any / not, or one fact term with exactly one operator. Data evaluated by Fire; there is no expression language.",
            "type": "object",
            "properties": {
                "all": { "type": "array", "items": { "$ref": "#" }, "minItems": 1 },
                "any": { "type": "array", "items": { "$ref": "#" }, "minItems": 1 },
                "not": { "$ref": "#" },
                "fact": fact,
                "eq": scalar_or_computed,
                "ne": scalar_or_computed,
                "in": scalar_list,
                "has": scalar,
                "has_any": scalar_list,
                "has_all": scalar_list,
                "gt": number_or_computed,
                "gte": number_or_computed,
                "lt": number_or_computed,
                "lte": number_or_computed,
                "ver_gte": { "type": "string", "maxLength": 64 },
                "ver_lt": { "type": "string", "maxLength": 64 },
                "exists": { "type": "boolean" },
                "matches": { "type": "string", "pattern": "^\\^", "maxLength": 256 },
            },
            "additionalProperties": false,
            "oneOf": [
                { "required": ["all"], "maxProperties": 1 },
                { "required": ["any"], "maxProperties": 1 },
                { "required": ["not"], "maxProperties": 1 },
                {
                    "required": ["fact"],
                    "minProperties": 2,
                    "maxProperties": 2,
                    "not": { "anyOf": [{ "required": ["all"] }, { "required": ["any"] }, { "required": ["not"] }] },
                },
            ],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(value: &Value) -> Result<Predicate, String> {
        Predicate::from_value(value)
    }

    #[test]
    fn parses_the_shape_of_the_design() {
        let source = json!({
            "all": [
                { "fact": "os.family", "eq": "windows" },
                { "fact": "summary.usable_backends", "has": "cuda13" },
                { "fact": "gpus[best].driver.version", "ver_gte": "580.0" },
                { "not": { "fact": "summary.tags", "has_any": ["container", "wsl2", "vgpu"] } }
            ]
        });
        let predicate = parse(&source).unwrap();
        let Predicate::All(items) = &predicate else {
            panic!("expected all");
        };
        assert_eq!(items.len(), 4);
        assert_eq!(
            predicate
                .facts()
                .iter()
                .map(|f| f.as_str())
                .collect::<Vec<_>>(),
            [
                "os.family",
                "summary.usable_backends",
                "gpus[best].driver.version",
                "summary.tags"
            ]
        );
        assert_eq!(serde_json::to_value(&predicate).unwrap(), source);
    }

    #[test]
    fn every_operator_of_the_grammar_round_trips() {
        for value in [
            json!({ "fact": "os.family", "eq": "linux" }),
            json!({ "fact": "memory.total_bytes", "ne": 0.0 }),
            json!({ "fact": "cpu.vendor", "in": ["intel", "amd"] }),
            json!({ "fact": "summary.tags", "has": "container" }),
            json!({ "fact": "summary.tags", "has_any": ["a", "b"] }),
            json!({ "fact": "summary.tags", "has_all": ["a", "b"] }),
            json!({ "fact": "memory.available_bytes", "gt": 1.0 }),
            json!({ "fact": "memory.available_bytes", "gte": 1.0 }),
            json!({ "fact": "memory.available_bytes", "lt": 1.0 }),
            json!({ "fact": "memory.available_bytes", "lte": 1.0 }),
            json!({ "fact": "gpus[best].driver.version", "ver_gte": "580.0" }),
            json!({ "fact": "gpus[best].driver.version", "ver_lt": "581" }),
            json!({ "fact": "power.on_ac", "exists": true }),
            json!({ "fact": "summary.hardware_class", "matches": "^cpu\\." }),
            json!({ "fact": "storage[model_store].free_bytes", "gte": { "artifacts_total": 1.5 } }),
        ] {
            let predicate = parse(&value).unwrap_or_else(|e| panic!("{value}: {e}"));
            assert_eq!(serde_json::to_value(&predicate).unwrap(), value);
        }
        let mut keys: Vec<&str> = Operator::KEYS.to_vec();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), 14);
    }

    #[test]
    fn refuses_anything_outside_the_grammar() {
        for (value, why) in [
            (json!({ "fact": "os.family" }), "no operator"),
            (
                json!({ "fact": "os.family", "eq": "linux", "ne": "windows" }),
                "two operators",
            ),
            (
                json!({ "all": [{ "fact": "os.family", "eq": "linux" }], "eq": 1 }),
                "a combinator with an operator",
            ),
            (json!({ "all": [] }), "an empty combinator"),
            (json!({ "any": {} }), "a combinator that is not a list"),
            (
                json!({ "fact": "os.family", "startswith": "win" }),
                "an unknown operator",
            ),
            (
                json!({ "fact": "weather.today", "eq": "rain" }),
                "an unknown fact root",
            ),
            (
                json!({ "fact": "gpus", "eq": 1 }),
                "gpus without a selector",
            ),
            (
                json!({ "fact": "gpus[first].vram_bytes", "gt": 1 }),
                "an unknown selector",
            ),
            (
                json!({ "fact": "summary.hardware_class", "matches": "cpu\\." }),
                "an unanchored pattern",
            ),
            (
                json!({ "fact": "power.on_ac", "exists": "yes" }),
                "exists with a string",
            ),
            (
                json!({ "fact": "summary.tags", "has_any": [] }),
                "an empty list",
            ),
            (json!("os.family"), "not an object"),
        ] {
            assert!(parse(&value).is_err(), "{why}: {value}");
        }
    }

    #[test]
    fn fact_paths_keep_their_shape() {
        for good in [
            "os",
            "os.family",
            "gpus[all].vram_bytes",
            "storage[state_root].free_bytes",
            "summary.usable_model_memory_bytes",
            "installed.engines",
            "load.cpu_other_percent",
            "load.memory_available_bytes",
            "plan.intent",
            "found.libraries",
            "found.libraries_missing",
        ] {
            let path: FactPath = good.parse().unwrap_or_else(|_| panic!("{good}"));
            assert_eq!(path.as_str(), good);
        }
        let path: FactPath = "gpus[best].driver.version".parse().unwrap();
        assert_eq!(path.root(), "gpus[best]");
        assert_eq!(path.segments().collect::<Vec<_>>(), ["driver", "version"]);
        // The card a best-device rule is being tried against has the shape of a card.
        let candidate: FactPath = "gpus[candidate].vram_total_bytes".parse().unwrap();
        assert_eq!(candidate.root(), "gpus[candidate]");
        for bad in [
            "",
            "os.Family",
            "os..family",
            "os.family.",
            "GPUS[best]",
            "memory.total-bytes",
        ] {
            assert!(bad.parse::<FactPath>().is_err(), "{bad}");
        }
    }
}
