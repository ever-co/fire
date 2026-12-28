// SPDX-License-Identifier: Apache-2.0
//! An engine's article, as far as the memory planner reads it (spec F06, D-F06-11).
//!
//! The knowledge base owns this shape: `schema/1/article-engine.schema.json` is the contract, and
//! the types here follow it. Only what Fire reasons about is typed. Everything else an engine
//! article carries — its pin, its platforms, its recipes — stays open, because nothing in the
//! estimator reads it and a field Fire does not read is not Fire's to refuse.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::kb::article::ArticleMeta;

/// An engine article's frontmatter, read out of `index/articles.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EngineEntry {
    /// The engine's id, `engine.<slug>`.
    pub id: String,
    /// What the pinned build holds in memory beyond a model's weights, its context cache and its
    /// fixed state: the engine's own working memory. A planner adds every term to every plan for
    /// this engine. Empty when the article states none, and none is then planned.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buffers: Vec<BufferTerm>,
    /// The engine's switches that must stay off (spec F04, D-F04-178; the knowledge base's
    /// `KR-FREQ-13`). Empty: the article states none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinned_off: Vec<PinnedSwitch>,
    /// Everything else the article carries. Kept, never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// One switch of an engine that must stay off: an argument or an environment name, the one
/// literal it may be given where there is one, and why (D-F04-178). The schema states exactly
/// one of `arg` and `env`; a reader checks it again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PinnedSwitch {
    /// The argument, as an argument array would hold it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arg: Option<String>,
    /// The environment name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// The one literal the switch may be given. Absent: it may not be set at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Why it stays off, for a person.
    pub why: String,
}

impl EngineEntry {
    /// Reads an engine out of the frontmatter `index/articles.json` carries.
    ///
    /// An article that does not fit the shape is an error for **that engine**: a candidate that
    /// would run on it cannot be planned, and says so. One unreadable engine never hides another.
    pub fn from_meta(meta: &ArticleMeta) -> Result<Self, serde_json::Error> {
        serde_json::from_value(serde_json::to_value(meta)?)
    }
}

/// What an engine's article states of how one of its services drafts tokens (spec F06, D-F06-114;
/// the knowledge base's `R-F06-10`): the article's `drafting`, by the service's id. Read by
/// itself and not as a part of [`EngineEntry`], so that a statement this Fire cannot read leaves
/// the engine as plannable as it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum DraftingStatement {
    /// The same on every start.
    Always {
        /// The method.
        method: String,
        /// The role of the build's part that drafts. Absent: no file of its own does.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<String>,
    },
    /// By the value a parameter of the recipe has.
    ByParam {
        /// The parameter, by its name in the recipe.
        param: String,
        /// The method for each of its values.
        methods: BTreeMap<String, String>,
        /// The role of the build's part that drafts. Absent: no file of its own does.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<String>,
    },
}

impl DraftingStatement {
    /// What the article states of `service`. `None`: nothing. `Err`: a statement in neither
    /// form.
    pub fn of(meta: &ArticleMeta, service: &str) -> Option<Result<Self, serde_json::Error>> {
        let stated = meta.field("drafting")?.get(service)?;
        Some(Self::deserialize(stated))
    }
}

/// One term of an engine's buffers, in one of four shapes.
///
/// A fixed size: `gib`. Or a size that follows from the model's vocabulary:
/// `bytes_per_vocab_entry` times the vocabulary of the model entry times `rows_per_sequence`, for
/// every sequence served at once. Or a size that follows from what a sequence cannot cut back:
/// `snapshots_per_sequence` copies of the fixed state of the model entry's linear groups and the
/// cache of its sliding groups at their window, for every sequence served at once. Or the cells
/// each sliding group's cache keeps beyond the windows of every sequence served at once:
/// `tokens_per_sliding_cache`, the whole rounded up to `sliding_cache_multiple` where it is
/// stated, at the group's cost per token (spec F06, D-F06-62). The schema allows exactly one of
/// the four, and a reader checks it again, because a term in none has no size and a term in two
/// has two.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BufferTerm {
    /// The term's name.
    pub id: String,
    /// A fixed size, in gibibytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gib: Option<f64>,
    /// Bytes per entry of the model's vocabulary, for one row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_per_vocab_entry: Option<u64>,
    /// How many rows of that size one sequence needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows_per_sequence: Option<u64>,
    /// How many copies of what one sequence cannot cut back the engine keeps, at most: the
    /// model's fixed state and the window of its sliding layers, each copy whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshots_per_sequence: Option<u64>,
    /// How many cells the engine keeps in each sliding group's cache beyond the windows of every
    /// sequence served at once (spec F06, D-F06-62).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_per_sliding_cache: Option<u64>,
    /// With `tokens_per_sliding_cache` only: the engine rounds each sliding group's cache,
    /// windows and those cells together, up to a whole multiple of this many cells. Absent:
    /// nothing is rounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sliding_cache_multiple: Option<u64>,
    /// What the term rests on.
    pub basis: BufferBasis,
    /// For a measured term: how many recorded loads the figure rests on, at least one. Absent
    /// for every other basis. Absent on a measured term is not nought: the schema requires it
    /// there, and a term without it is one a planner cannot weigh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u64>,
    /// What the knowledge base says of the term. Required of a proposal: what it rests on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The slots the term is counted for (the knowledge base's K07, D-K07-21). Absent: every
    /// slot the engine serves. Read and typed here; a term that states it is not sized by an
    /// estimator that does not plan per slot (spec F06 §16), which says so instead of counting
    /// it for every slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slots: Option<Vec<crate::kb::vocab::Slot>>,
    /// Fields a newer knowledge base of the same major added. Kept, and **not ignored**: a field
    /// this Fire does not read may be a third shape or a multiplier, so a term that carries one
    /// cannot be sized by this Fire, and the planner says so instead of planning less.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// What a buffer term rests on.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum BufferBasis {
    /// The engine's own documentation or source at the pinned build states it.
    Published,
    /// The knowledge base's own proposal, with what it rests on in the term's note.
    Proposal,
    /// Recorded loads of this project replaced a proposal; the term's `rows` says how many.
    Measured,
}

impl BufferBasis {
    /// The word the knowledge base uses.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Published => "published",
            Self::Proposal => "proposal",
            Self::Measured => "measured",
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::kb::ArticlesIndex;
    use crate::kb::vocab::ArticleType;

    /// `index/articles.json` of knowledge-base release `edge` 53, byte for byte as the knowledge
    /// base's own compiler wrote it. Not written by hand: see the note beside the file.
    const WITH_BUFFERS: &str = include_str!("../../tests/kb/edge-53/index/articles.json");
    /// The same index of release 43, from before an engine could state its buffers.
    const BEFORE: &str = include_str!("../../tests/kb/edge-43/index/articles.json");

    fn engines(index: &str) -> Vec<EngineEntry> {
        let index: ArticlesIndex = serde_json::from_str(index).unwrap();
        index
            .items
            .iter()
            .filter(|article| article.article_type == ArticleType::Engine)
            .map(|article| EngineEntry::from_meta(&article.meta).unwrap())
            .collect()
    }

    #[test]
    fn a_published_engine_reads_with_its_buffers_as_the_knowledge_base_wrote_them() {
        let engines = engines(WITH_BUFFERS);
        assert_ne!(engines.len(), 0, "the release carries an engine");
        for engine in &engines {
            assert!(engine.id.starts_with("engine."));
            assert_ne!(engine.buffers.len(), 0, "{} states its buffers", engine.id);
            for term in &engine.buffers {
                // Exactly one shape, and nothing this Fire does not read.
                let fixed = term.gib.is_some();
                let per_vocabulary =
                    term.bytes_per_vocab_entry.is_some() && term.rows_per_sequence.is_some();
                assert!(fixed ^ per_vocabulary, "{}", term.id);
                assert_eq!(term.snapshots_per_sequence, None, "{}", term.id);
                assert_eq!(term.extra.len(), 0, "{}", term.id);
                // A proposal says what it rests on.
                if term.basis == BufferBasis::Proposal {
                    assert!(term.note.as_deref().is_some_and(|note| !note.is_empty()));
                }
            }
            // The release states one term of each shape and one of each basis.
            let bases: Vec<BufferBasis> = engine.buffers.iter().map(|term| term.basis).collect();
            assert!(bases.contains(&BufferBasis::Published));
            assert!(bases.contains(&BufferBasis::Proposal));
            // The rest of the article is kept and not read.
            assert!(engine.extra.contains_key("pin"));
            assert!(!engine.extra.contains_key("buffers"));
        }
    }

    #[test]
    fn an_engine_from_before_the_field_reads_and_states_none() {
        let engines = engines(BEFORE);
        assert_ne!(engines.len(), 0);
        for engine in &engines {
            assert_eq!(engine.buffers.len(), 0, "{}", engine.id);
            // Written back, it gains no `buffers`.
            let written = serde_json::to_value(engine).unwrap();
            assert_eq!(written.get("buffers"), None);
        }
    }

    #[test]
    fn a_term_keeps_what_this_fire_does_not_read_so_that_it_can_be_refused() {
        let term: BufferTerm = serde_json::from_value(serde_json::json!({
            "id": "attention",
            "bytes_per_context_token": 64,
            "basis": "published"
        }))
        .unwrap();
        assert_eq!(term.gib, None);
        assert_eq!(term.bytes_per_vocab_entry, None);
        assert!(term.extra.contains_key("bytes_per_context_token"));

        // A basis outside the list is refused: the list is closed.
        assert!(
            serde_json::from_value::<BufferTerm>(serde_json::json!({
                "id": "scratch", "gib": 1, "basis": "guessed"
            }))
            .is_err()
        );
    }

    #[test]
    fn a_measured_term_reads_with_the_rows_it_rests_on() {
        let term: BufferTerm = serde_json::from_value(serde_json::json!({
            "id": "scratch", "gib": 0.25, "basis": "measured", "rows": 12
        }))
        .unwrap();
        assert_eq!(term.basis, BufferBasis::Measured);
        assert_eq!(term.rows, Some(12));
        // `rows` is a field this Fire reads, so it is not among the ones it must refuse.
        assert_eq!(term.extra.len(), 0);
        assert_eq!(BufferBasis::Measured.as_str(), "measured");

        // A published term states no rows, and none is written back as nought.
        let published: BufferTerm = serde_json::from_value(serde_json::json!({
            "id": "graph", "gib": 0.5, "basis": "published"
        }))
        .unwrap();
        assert_eq!(published.rows, None);
        assert_eq!(serde_json::to_value(&published).unwrap().get("rows"), None);
    }
}
