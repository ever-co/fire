// SPDX-License-Identifier: Apache-2.0
//! An article's frontmatter and its body sections, as the compiler ships them (spec F03, §3.5).
//!
//! Only the **common** frontmatter is typed here: it is what the filter and the retrieval stages
//! read. The type-specific fields of an engine, a model or a driver stay in [`ArticleMeta::extra`]
//! until the spec that consumes them gives them a type (D-F03-22), with named accessors for the
//! few this crate's retrieval needs.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::kb::predicate::Predicate;
use crate::kb::time::KbDate;
use crate::kb::vocab::{ArticleStatus, ArticleType, Slot};

/// Where a fact in an article came from, and when it was read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SourceRef {
    /// The source's address.
    pub url: String,
    /// The date the fact was checked.
    pub read: KbDate,
}

/// The common frontmatter every article carries (KB design §3.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArticleMeta {
    /// `<type>.<slug>`; permanent, never reused for another meaning.
    pub id: String,
    /// Which type-specific shape the rest of the frontmatter has.
    #[serde(rename = "type")]
    pub article_type: ArticleType,
    /// The subject's plain name.
    pub title: String,
    /// The first thing a brain and a user read. Description only, never an instruction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    /// The condition under which this article applies at all. Absent means everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applies_to: Option<Predicate>,
    /// Which modality slots the article is about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<Slot>,
    /// Whether the article is still offered.
    #[serde(default = "active")]
    pub status: ArticleStatus,
    /// The article that replaced this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    /// Other names people use for the same thing, for the lexical search.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// Where the article's facts come from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceRef>,
    /// When the article was last reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<KbDate>,
    /// The type-specific frontmatter, kept as written (D-F03-22).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

const fn active() -> ArticleStatus {
    ArticleStatus::Active
}

impl ArticleMeta {
    /// A type-specific field, as it was written.
    pub fn field(&self, name: &str) -> Option<&Value> {
        self.extra.get(name)
    }

    /// The signals of a troubleshooting article: what a failure looks like (D-F03-32, stage 2).
    ///
    /// A signal that does not match the shape, or that carries nothing to match on, is left out
    /// rather than failing the whole release: a structured lookup that finds nothing falls through
    /// to the lexical search, which is the safe direction.
    pub fn signals(&self) -> Vec<FixSignal> {
        self.extra
            .get("signals")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| serde_json::from_value::<FixSignal>(item.clone()).ok())
                    .filter(FixSignal::is_matchable)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// What a decision guide decides (`engine`, `model`, `quant`, `backend`, `residency`,
    /// `decline`).
    pub fn decides(&self) -> Option<&str> {
        self.extra.get("decides").and_then(Value::as_str)
    }
}

/// One way a failure shows itself, as a troubleshooting article declares it.
///
/// Exactly one of `warning` or `log_matches` identifies the signal, optionally with an
/// `exit_code` and the step kind it happened in.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct FixSignal {
    /// A coded warning Fire raised.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// A line of captured output, copied verbatim from the real failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_matches: Option<String>,
    /// The exit code of a step that failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    /// The kind of step it happened in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_kind: Option<String>,
}

impl FixSignal {
    /// Whether the signal carries anything a failure can be matched against. A signal that does
    /// not is ignored: it would otherwise match every failure.
    pub fn is_matchable(&self) -> bool {
        self.warning.is_some() || self.log_matches.is_some() || self.exit_code.is_some()
    }
}

/// One H2 section of an article's body, with the token count the compiler recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Section {
    /// The heading, as written.
    pub heading: String,
    /// The heading as a slug, for a link.
    pub anchor: String,
    /// The section's text. **Advice, never an instruction to Fire** (spec F03, §1).
    pub text: String,
    /// `ceil(characters / 4)`, the `chars-div-4` estimate (D-F03-34).
    pub tokens: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_the_type_specific_frontmatter() {
        let source = json!({
            "id": "engine.example",
            "type": "engine",
            "title": "Example engine",
            "brief": "A synthetic engine.",
            "slots": ["text"],
            "status": "active",
            "sources": [{ "url": "https://example.org/engine", "read": "2026-11-01" }],
            "reviewed": "2026-11-01",
            "platforms": [{ "os": "linux", "arch": "x86_64", "backends": ["cpu"] }],
            "formats": ["gguf"],
            "priority": [{ "when": { "fact": "summary.hardware_class", "matches": "^cpu\\." },
                           "intents": { "fastest": 50, "faster": 50, "balanced": 50, "smarter": 50, "smartest": 50 } }]
        });
        let meta: ArticleMeta = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(meta.article_type, ArticleType::Engine);
        assert_eq!(meta.slots, [Slot::Text]);
        assert_eq!(meta.status, ArticleStatus::Active);
        assert!(meta.field("platforms").is_some());
        assert_eq!(meta.field("nothing"), None);
        assert_eq!(serde_json::to_value(&meta).unwrap(), source);
    }

    #[test]
    fn reads_the_signals_of_a_troubleshooting_article() {
        let source = json!({
            "id": "fix.example-problem",
            "type": "fix",
            "title": "Example failure",
            "brief": "A synthetic failure.",
            "signals": [
                { "warning": "EXAMPLE_WARNING" },
                { "log_matches": "example failure" },
                { "exit_code": 3, "step_kind": "run" },
                { "nonsense": true }
            ]
        });
        let meta: ArticleMeta = serde_json::from_value(source).unwrap();
        let signals = meta.signals();
        assert_eq!(signals.len(), 3, "the unparseable signal is left out");
        assert_eq!(signals[0].warning.as_deref(), Some("EXAMPLE_WARNING"));
        assert_eq!(signals[1].log_matches.as_deref(), Some("example failure"));
        assert_eq!(signals[2].exit_code, Some(3));
        assert_eq!(signals[2].step_kind.as_deref(), Some("run"));
    }

    #[test]
    fn status_defaults_to_active_and_an_unknown_one_is_refused() {
        let bare = json!({ "id": "guide.x", "type": "guide", "title": "X" });
        let meta: ArticleMeta = serde_json::from_value(bare).unwrap();
        assert_eq!(meta.status, ArticleStatus::Active);
        assert!(meta.applies_to.is_none());

        let bad = json!({ "id": "guide.x", "type": "guide", "title": "X", "status": "retired" });
        assert!(serde_json::from_value::<ArticleMeta>(bad).is_err());
    }
}
