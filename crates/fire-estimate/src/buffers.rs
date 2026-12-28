// SPDX-License-Identifier: Apache-2.0
//! What an engine holds beyond a model's weights, cache and state (spec F06, D-F06-11).
//!
//! The figures are the engine article's, term by term, and each term says what it rests on. This
//! module finds the article of a candidate's engine and turns its terms into bytes for one
//! model. It decides nothing: a term it cannot size is a reason, never a smaller sum.

use std::collections::BTreeMap;

use fire_types::calibration::BufferCalibration;
use fire_types::kb::{
    ArticleEntry, ArticleType, BufferBasis, BufferTerm, EngineEntry, ModelArchitecture,
};
use fire_types::{BufferEvidence, KbRef, Reason, ReasonCode};

use crate::budget::whole_bytes;
use crate::memory::{SlidingCache, sliding_caches, snapshot_bytes};

/// The bytes in a gibibyte, the unit a fixed term is stated in.
const BYTES_PER_GIB: f64 = 1_073_741_824.0;

/// What a release says of one engine's buffers.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineBuffers<'e> {
    /// The release carries no article for the engine, or its article states no buffers. None is
    /// planned, and the plan says so.
    NotStated,
    /// The engine's article states them.
    Stated(&'e EngineEntry),
    /// The engine's article does not fit the shape this Fire reads. A candidate on that engine
    /// cannot be planned; the reason says why.
    Unreadable(Reason),
}

/// The engine articles of a release, read once and found by id.
#[derive(Debug, Default)]
pub struct Engines {
    read: BTreeMap<String, Result<EngineEntry, String>>,
}

impl Engines {
    /// Reads every engine article out of a release's articles.
    pub fn of(articles: &[ArticleEntry]) -> Self {
        let read = articles
            .iter()
            .filter(|article| article.article_type == ArticleType::Engine)
            .map(|article| (article.id.clone(), for_planning(&article.meta)))
            .collect();
        Self { read }
    }

    /// What the release says of the buffers of the engine with this id.
    pub fn buffers(&self, engine: &str) -> EngineBuffers<'_> {
        match self.read.get(engine) {
            None => EngineBuffers::NotStated,
            Some(Ok(entry)) if entry.buffers.is_empty() => EngineBuffers::NotStated,
            Some(Ok(entry)) => EngineBuffers::Stated(entry),
            Some(Err(why)) => EngineBuffers::Unreadable(Reason::new(
                ReasonCode::BuffersUnknown,
                format!(
                    "The article of `{engine}` does not fit the shape this Fire reads, so what \
                     the engine needs beyond weights, cache and state is not known: {why}."
                ),
            )),
        }
    }
}

/// An engine's article as the planner reads it (spec F03): its buffers. The article
/// is read whole first. Only when that fails, and it states switches that must stay off, is it
/// read again without them: no planner reads `pinned_off`, so a switch in a shape of a newer
/// knowledge base keeps no candidate of the engine out. A buffer term that does not read still
/// does, and the reason is the whole article's.
fn for_planning(meta: &fire_types::kb::ArticleMeta) -> Result<EngineEntry, String> {
    EngineEntry::from_meta(meta).or_else(|whole| {
        let unread = || whole.to_string();
        let mut value = serde_json::to_value(meta).map_err(|_| unread())?;
        let had_switches = value
            .as_object_mut()
            .and_then(|object| object.remove("pinned_off"))
            .is_some();
        if !had_switches {
            return Err(unread());
        }
        serde_json::from_value::<EngineEntry>(value).map_err(|_| unread())
    })
}

/// What one model brings to the size of an engine's buffer terms, for the sequences a plan serves
/// at once (spec F06, D-F06-11, D-F06-61, D-F06-62).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sizing {
    /// The slot the model is planned for: a term that names the slots it is for is counted only
    /// for them (spec F06, D-F06-80; the knowledge base's R-F-M6-12). `None`: every term counts,
    /// as before a term could name its slots.
    pub slot: Option<fire_types::kb::Slot>,
    /// The model entry's vocabulary. `None`: it states none.
    pub vocab: Option<u64>,
    /// What one sequence holds that cannot be cut back ([`crate::memory::snapshot_bytes`]).
    /// `None`: it has no size.
    pub snapshot: Option<u64>,
    /// Every sliding group's window and cost a token ([`crate::memory::sliding_caches`]).
    /// `None`: a sliding group has no size.
    pub sliding: Option<Vec<SlidingCache>>,
    /// How many sequences the plan serves at once: one at least.
    pub sequences: u64,
}

impl Sizing {
    /// What `architecture` brings, for `sequences` sequences (nought is one).
    pub fn of(architecture: &ModelArchitecture, sequences: u64) -> Self {
        Self {
            slot: None,
            vocab: architecture.vocab,
            snapshot: snapshot_bytes(architecture),
            sliding: sliding_caches(architecture),
            sequences: sequences.max(1),
        }
    }
}

/// The buffers of one model on one engine, term by term, in bytes.
///
/// A fixed term is its size. A term per vocabulary entry is `bytes_per_vocab_entry` times
/// `rows_per_sequence` times the model's vocabulary, for each sequence (D-F06-61). A term in
/// copies is `snapshots_per_sequence` times what one sequence of the model holds that cannot be
/// cut back, for each sequence (D-F06-47a); nought for a model with nothing of the kind. A term
/// in cells beyond the sliding caches' windows is, for each sliding group of window `w` and `n`
/// sequences, `tokens_per_sliding_cache` cells added to the `w × n` the cache already counts,
/// the two rounded up together to `sliding_cache_multiple` where it is stated, at the group's
/// cost per token (D-F06-62); nought for a model with no sliding group.
///
/// # Errors
///
/// `BUFFERS_UNKNOWN`, naming the term, when a term cannot be sized: it needs the vocabulary and
/// the model entry states none, it is in copies or in cells and the model's sliding groups or the
/// part that cannot be cut back have no size, it is in none of the four shapes or in more than
/// one, it carries a field this Fire does not read, or its size is not a number of bytes.
pub fn size(
    engine: &EngineEntry,
    model: &str,
    sizing: &Sizing,
) -> Result<Vec<BufferEvidence>, Reason> {
    engine
        .buffers
        .iter()
        // A term that names its slots is not the engine's for any other (D-F06-80).
        .filter(|term| {
            sizing.slot.is_none_or(|slot| {
                term.slots
                    .as_ref()
                    .is_none_or(|slots| slots.contains(&slot))
            })
        })
        .map(|term| {
            let bytes = bytes_of(term, sizing).map_err(|why| {
                Reason::new(
                    ReasonCode::BuffersUnknown,
                    format!(
                        "The buffers of `{}` cannot be sized for `{model}`: its term `{}` {why}.",
                        engine.id, term.id
                    ),
                )
            })?;
            Ok(BufferEvidence {
                engine: KbRef::from(engine.id.as_str()),
                term: term.id.clone(),
                bytes,
                basis: term.basis,
                note: term.note.clone(),
            })
        })
        .collect()
}

/// The engine's article with the part of its buffers that is a proposal replaced by what was
/// observed on this machine (spec F06, D-F06-31, D-F06-37): its published and measured terms
/// stay as they are, and the proposal terms become one measured term. An article whose buffers
/// hold no proposal is given back as it is.
pub(crate) fn with_observed(engine: &EngineEntry, seen: &BufferCalibration) -> EngineEntry {
    let mut calibrated = engine.clone();
    if !calibrated
        .buffers
        .iter()
        .any(|term| term.basis == BufferBasis::Proposal)
    {
        return calibrated;
    }
    calibrated
        .buffers
        .retain(|term| term.basis != BufferBasis::Proposal);
    // A whole number of bytes over a power of two is exact in a float, and back.
    #[allow(clippy::cast_precision_loss)]
    let gib = seen.bytes as f64 / BYTES_PER_GIB;
    calibrated.buffers.push(BufferTerm {
        id: "observed".to_owned(),
        gib: Some(gib),
        bytes_per_vocab_entry: None,
        rows_per_sequence: None,
        snapshots_per_sequence: None,
        tokens_per_sliding_cache: None,
        sliding_cache_multiple: None,
        basis: BufferBasis::Measured,
        rows: Some(seen.observations.len() as u64),
        note: Some(format!(
            "Observed on this machine: what the engine held beyond its weights, cache, state \
             and published terms, the largest of {} recorded load(s). It replaces the \
             knowledge base's proposal.",
            seen.observations.len()
        )),
        slots: None,
        extra: BTreeMap::new(),
    });
    calibrated
}

/// One term in bytes, or why it has no size.
fn bytes_of(term: &BufferTerm, sizing: &Sizing) -> Result<u64, String> {
    if let Some(unread) = term.extra.keys().next() {
        // A field a newer knowledge base added may be another shape or a multiplier. Planning
        // the part this Fire understands would plan less than the engine needs.
        return Err(format!("carries `{unread}`, which this Fire does not read"));
    }
    let too_large = || "is larger than a byte count can hold".to_owned();
    let sequences = sizing.sequences.max(1);
    match (
        term.gib,
        term.bytes_per_vocab_entry,
        term.rows_per_sequence,
        term.snapshots_per_sequence,
        term.tokens_per_sliding_cache,
        term.sliding_cache_multiple,
    ) {
        (Some(gib), None, None, None, None, None) => whole_bytes(gib * BYTES_PER_GIB)
            .ok_or_else(|| "states a size that is not a number of bytes".to_owned()),
        (None, Some(per_entry), Some(rows), None, None, None) => {
            let Some(vocab) = sizing.vocab else {
                return Err(
                    "is a size per vocabulary entry, and the model entry states no vocabulary"
                        .to_owned(),
                );
            };
            // One set of rows per sequence (D-F06-61).
            per_entry
                .checked_mul(rows)
                .and_then(|per_row_set| per_row_set.checked_mul(vocab))
                .and_then(|one| one.checked_mul(sequences))
                .ok_or_else(too_large)
        }
        (None, None, None, Some(copies), None, None) => {
            let Some(one) = sizing.snapshot else {
                return Err(no_sliding_size(
                    "a number of copies of what a sequence cannot cut back",
                ));
            };
            copies
                .checked_mul(one)
                .and_then(|per_sequence| per_sequence.checked_mul(sequences))
                .ok_or_else(too_large)
        }
        (None, None, None, None, Some(cells), multiple) => {
            let Some(caches) = &sizing.sliding else {
                return Err(no_sliding_size(
                    "a number of cells beyond each sliding cache's windows",
                ));
            };
            if multiple == Some(0) {
                return Err("rounds a sliding cache to a multiple of nought cells".to_owned());
            }
            caches.iter().try_fold(0_u64, |total, cache| {
                let windows = cache.window.checked_mul(sequences).ok_or_else(too_large)?;
                let held = windows.checked_add(cells).ok_or_else(too_large)?;
                let rounded = match multiple {
                    Some(multiple) => held
                        .div_ceil(multiple)
                        .checked_mul(multiple)
                        .ok_or_else(too_large)?,
                    None => held,
                };
                (rounded - windows)
                    .checked_mul(cache.bytes_per_token)
                    .and_then(|bytes| total.checked_add(bytes))
                    .ok_or_else(too_large)
            })
        }
        _ => Err(
            "is not exactly one of a fixed size, a size per vocabulary entry with its rows, a \
             number of copies of what a sequence cannot cut back and a number of cells beyond \
             each sliding cache's windows"
                .to_owned(),
        ),
    }
}

/// Why a term sized on the model's sliding groups has no size; `what` names the shape.
fn no_sliding_size(what: &str) -> String {
    format!(
        "is {what}, and the model entry does not give the heads, width and window of every \
         sliding group"
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fire_types::kb::{ArticlesIndex, BufferBasis};

    /// What a model brings for one sequence: its vocabulary and the size of one copy, and no
    /// sliding group.
    pub(crate) fn one(vocab: Option<u64>, snapshot: Option<u64>) -> Sizing {
        Sizing {
            slot: None,
            vocab,
            snapshot,
            sliding: Some(Vec::new()),
            sequences: 1,
        }
    }

    /// The articles of a release whose engine states its buffers, and of a release from
    /// before any did. Both as their compiler wrote them.
    const WITH_BUFFERS: &str =
        include_str!("../../fire-types/tests/kb/edge-53/index/articles.json");
    const BEFORE: &str = include_str!("../../fire-types/tests/kb/edge-43/index/articles.json");

    pub(crate) fn articles_with_buffers() -> Vec<ArticleEntry> {
        let index: ArticlesIndex = serde_json::from_str(WITH_BUFFERS).unwrap();
        index.items
    }

    pub(crate) fn articles_before() -> Vec<ArticleEntry> {
        let index: ArticlesIndex = serde_json::from_str(BEFORE).unwrap();
        index.items
    }

    /// The ids of the engines a release carries, read from the data and never written here.
    pub(crate) fn engine_ids(articles: &[ArticleEntry]) -> Vec<String> {
        articles
            .iter()
            .filter(|article| article.article_type == ArticleType::Engine)
            .map(|article| article.id.clone())
            .collect()
    }

    #[test]
    fn the_published_terms_come_to_bytes_through_the_terms_own_numbers() {
        let articles = articles_with_buffers();
        let engines = Engines::of(&articles);
        let ids = engine_ids(&articles);
        assert_ne!(ids.len(), 0);
        for id in &ids {
            let EngineBuffers::Stated(engine) = engines.buffers(id) else {
                panic!("{id} states its buffers in this release");
            };
            let vocab = 200_000;
            let sized = size(engine, "model.any", &one(Some(vocab), Some(1))).unwrap();
            assert_eq!(sized.len(), engine.buffers.len());
            // No term of a release from before the third shape is in copies: what a sequence
            // cannot cut back is not needed, and its size, or its absence, changes nothing.
            assert_eq!(
                size(engine, "model.any", &one(Some(vocab), None)).unwrap(),
                sized
            );
            assert_eq!(
                size(engine, "model.any", &one(Some(vocab), Some(u64::MAX))).unwrap(),
                sized
            );
            for (evidence, term) in sized.iter().zip(&engine.buffers) {
                assert_eq!(evidence.engine.as_str(), id);
                assert_eq!(evidence.term, term.id);
                assert_eq!(evidence.basis, term.basis);
                assert_eq!(evidence.note, term.note);
                // Each figure is the article's own, through the arithmetic of its shape.
                let expected = match (
                    term.gib,
                    term.bytes_per_vocab_entry,
                    term.rows_per_sequence,
                    term.snapshots_per_sequence,
                ) {
                    (Some(gib), None, None, None) => whole_bytes(gib * BYTES_PER_GIB).unwrap(),
                    (None, Some(per_entry), Some(rows), None) => per_entry * rows * vocab,
                    other => panic!("{}: {other:?}", term.id),
                };
                assert_eq!(evidence.bytes, expected, "{}", term.id);
            }
            // A term per vocabulary entry moves with the vocabulary, and a fixed one does not.
            let larger = size(engine, "model.any", &one(Some(vocab * 2), Some(1))).unwrap();
            for ((small, large), term) in sized.iter().zip(&larger).zip(&engine.buffers) {
                if term.gib.is_some() {
                    assert_eq!(small.bytes, large.bytes);
                } else {
                    assert_eq!(small.bytes * 2, large.bytes);
                }
            }
            // The release states a proposal among them, and says what it rests on.
            assert!(sized.iter().any(|evidence| {
                evidence.basis == BufferBasis::Proposal && evidence.note.is_some()
            }));
        }
    }

    #[test]
    fn a_release_from_before_the_field_and_an_engine_it_does_not_carry_state_none() {
        let articles = articles_before();
        let engines = Engines::of(&articles);
        for id in engine_ids(&articles) {
            assert_eq!(engines.buffers(&id), EngineBuffers::NotStated);
        }
        assert_eq!(
            engines.buffers("engine.not-in-this-release"),
            EngineBuffers::NotStated
        );
        assert_eq!(
            Engines::of(&[]).buffers("engine.any"),
            EngineBuffers::NotStated
        );
    }

    /// The first engine of the release that states its buffers, to change in memory.
    fn stated() -> EngineEntry {
        let articles = articles_with_buffers();
        let engines = Engines::of(&articles);
        let id = engine_ids(&articles).remove(0);
        match engines.buffers(&id) {
            EngineBuffers::Stated(engine) => engine.clone(),
            other => panic!("{other:?}"),
        }
    }

    /// Spec F03: a switch of `pinned_off` in a shape this Fire does not read keeps no
    /// candidate of the engine out, because no planner reads it; a buffer term that does not
    /// read still makes the buffers unknown.
    #[test]
    fn a_switch_this_fire_cannot_read_leaves_the_buffers_as_they_read() {
        let articles = articles_with_buffers();
        let id = engine_ids(&articles).remove(0);
        let before = match Engines::of(&articles).buffers(&id) {
            EngineBuffers::Stated(engine) => engine.buffers.clone(),
            other => panic!("{other:?}"),
        };
        let with = |meta: serde_json::Value| -> Vec<ArticleEntry> {
            articles
                .iter()
                .cloned()
                .map(|mut article| {
                    if article.id == id {
                        let mut value = serde_json::to_value(&article.meta).unwrap();
                        for (key, item) in meta.as_object().unwrap() {
                            value[key] = item.clone();
                        }
                        article.meta = serde_json::from_value(value).unwrap();
                    }
                    article
                })
                .collect()
        };

        // A switch with a member a newer knowledge base added, and one in no shape at all.
        let newer = with(serde_json::json!({ "pinned_off": [
            { "arg": "--some-switch", "why": "It must stay off.", "since": "2027-01-01" },
            "--another-switch"
        ] }));
        match Engines::of(&newer).buffers(&id) {
            EngineBuffers::Stated(engine) => assert_eq!(engine.buffers, before),
            other => panic!("{other:?}"),
        }

        // A switch that reads is read, as before.
        let known = with(serde_json::json!({ "pinned_off": [
            { "arg": "--some-switch", "why": "It must stay off." }
        ] }));
        match Engines::of(&known).buffers(&id) {
            EngineBuffers::Stated(engine) => {
                assert_eq!(engine.buffers, before);
                assert_eq!(engine.pinned_off.len(), 1);
            }
            other => panic!("{other:?}"),
        }

        // A buffer term that does not read is still the engine's reason, switches or not.
        let mut broken = serde_json::to_value(&before).unwrap();
        broken[0]["basis"] = serde_json::json!("a-word-of-a-newer-knowledge-base");
        let unread = with(serde_json::json!({
            "buffers": broken,
            "pinned_off": [{ "arg": "--some-switch", "why": "It must stay off.", "since": "x" }]
        }));
        match Engines::of(&unread).buffers(&id) {
            EngineBuffers::Unreadable(reason) => {
                assert_eq!(reason.code, ReasonCode::BuffersUnknown);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_term_that_cannot_be_sized_is_a_reason_and_never_a_smaller_sum() {
        let engine = stated();
        let code = |engine: &EngineEntry, vocab: Option<u64>| {
            let error = size(engine, "model.any", &one(vocab, Some(1))).unwrap_err();
            assert_eq!(error.code, ReasonCode::BuffersUnknown);
            assert!(error.detail.contains(&engine.id), "{}", error.detail);
            error.detail
        };

        // The model entry states no vocabulary, and a term is a size per vocabulary entry.
        assert!(engine.buffers.iter().any(|term| term.gib.is_none()));
        let why = code(&engine, None);
        assert!(why.contains("states no vocabulary"), "{why}");

        // A field this Fire does not read, as a newer knowledge base might add one.
        let mut newer = engine.clone();
        newer.buffers[0]
            .extra
            .insert("times_slots".to_owned(), serde_json::json!(true));
        let why = code(&newer, Some(1));
        assert!(why.contains("`times_slots`"), "{why}");
        assert!(why.contains(&format!("`{}`", newer.buffers[0].id)), "{why}");

        // Both shapes at once, and neither.
        let mut both = engine.clone();
        for term in &mut both.buffers {
            term.gib = Some(1.0);
            term.bytes_per_vocab_entry = Some(1);
            term.rows_per_sequence = Some(1);
        }
        code(&both, Some(1));
        let mut neither = engine.clone();
        for term in &mut neither.buffers {
            term.gib = None;
            term.bytes_per_vocab_entry = None;
            term.rows_per_sequence = None;
        }
        code(&neither, Some(1));

        // A size that is not a number of bytes, and one no byte count can hold.
        let mut negative = engine.clone();
        for term in &mut negative.buffers {
            if term.gib.is_some() {
                term.gib = Some(-1.0);
            }
        }
        code(&negative, Some(1));
        let why = code(&engine, Some(u64::MAX));
        assert!(why.contains("larger than a byte count"), "{why}");
    }

    #[test]
    fn a_term_in_copies_is_that_many_times_what_a_sequence_cannot_cut_back() {
        let mut engine = stated();
        engine.buffers.push(BufferTerm {
            id: "checkpoints".to_owned(),
            gib: None,
            bytes_per_vocab_entry: None,
            rows_per_sequence: None,
            snapshots_per_sequence: Some(3),
            tokens_per_sliding_cache: None,
            sliding_cache_multiple: None,
            basis: BufferBasis::Proposal,
            rows: None,
            note: Some("Three copies, for the test.".to_owned()),
            slots: None,
            extra: BTreeMap::new(),
        });
        let others = size(&stated(), "model.any", &one(Some(1_000), Some(7))).unwrap();
        let sized = size(&engine, "model.any", &one(Some(1_000), Some(7))).unwrap();
        // The other terms are what they were, and the new one is three copies of seven bytes.
        assert_eq!(&sized[..others.len()], others.as_slice());
        let copies = sized.last().unwrap();
        assert_eq!(copies.term, "checkpoints");
        assert_eq!(copies.bytes, 21);
        assert_eq!(copies.basis, BufferBasis::Proposal);
        // A model with nothing that cannot be cut back pays nothing for it.
        let none = size(&engine, "model.any", &one(Some(1_000), Some(0))).unwrap();
        assert_eq!(none.last().unwrap().bytes, 0);

        // Without a size for one copy the term cannot be sized, and the reason says why.
        let error = size(&engine, "model.any", &one(Some(1_000), None)).unwrap_err();
        assert_eq!(error.code, ReasonCode::BuffersUnknown);
        assert!(error.detail.contains("`checkpoints`"), "{}", error.detail);
        assert!(error.detail.contains("sliding group"), "{}", error.detail);
        // In copies and another shape at once, it has two sizes and gets none.
        let mut two = engine.clone();
        two.buffers.last_mut().unwrap().gib = Some(1.0);
        let error = size(&two, "model.any", &one(Some(1_000), Some(7))).unwrap_err();
        assert!(error.detail.contains("not exactly one"), "{}", error.detail);
        // As many copies as no byte count can hold.
        let error = size(&engine, "model.any", &one(Some(1_000), Some(u64::MAX))).unwrap_err();
        assert!(
            error.detail.contains("larger than a byte count"),
            "{}",
            error.detail
        );
    }

    /// A term written in the test, in the fourth shape (D-F06-62).
    fn sliding_term(cells: Option<u64>, multiple: Option<u64>) -> BufferTerm {
        BufferTerm {
            id: "sliding_batch".to_owned(),
            gib: None,
            bytes_per_vocab_entry: None,
            rows_per_sequence: None,
            snapshots_per_sequence: None,
            tokens_per_sliding_cache: cells,
            sliding_cache_multiple: multiple,
            basis: BufferBasis::Published,
            rows: None,
            note: None,
            slots: None,
            extra: BTreeMap::new(),
        }
    }

    /// A model with one sliding group of `window`, `cost` bytes a token, for `sequences`.
    fn windowed(window: u64, cost: u64, sequences: u64) -> Sizing {
        Sizing {
            slot: None,
            vocab: Some(1_000),
            snapshot: Some(window * cost),
            sliding: Some(vec![SlidingCache {
                window,
                bytes_per_token: cost,
            }]),
            sequences,
        }
    }

    #[test]
    fn a_term_per_sequence_is_counted_for_every_sequence_and_a_fixed_one_once() {
        // A-F06-37: the release's terms (a fixed one and one per vocabulary entry) and a term in
        // copies, at one, two and three sequences.
        let mut engine = stated();
        let mut copies = sliding_term(None, None);
        copies.id = "checkpoints".to_owned();
        copies.snapshots_per_sequence = Some(2);
        engine.buffers.push(copies);
        let at = |sequences: u64| {
            let mut sizing = one(Some(1_000), Some(7));
            sizing.sequences = sequences;
            size(&engine, "model.any", &sizing).unwrap()
        };
        let single = at(1);
        // Nought sequences is one.
        assert_eq!(at(0), single);
        for sequences in [2, 3] {
            for ((many, first), term) in at(sequences).iter().zip(&single).zip(&engine.buffers) {
                if term.gib.is_some() {
                    assert_eq!(many.bytes, first.bytes, "{}", term.id);
                } else {
                    assert_eq!(many.bytes, first.bytes * sequences, "{}", term.id);
                }
            }
        }
        // The release's own term per vocabulary entry: four bytes and one row for each.
        let logits = engine
            .buffers
            .iter()
            .position(|term| term.bytes_per_vocab_entry.is_some())
            .unwrap();
        let per_row = engine.buffers[logits].bytes_per_vocab_entry.unwrap()
            * engine.buffers[logits].rows_per_sequence.unwrap()
            * 1_000;
        assert_eq!(single[logits].bytes, per_row);
        assert_eq!(at(2)[logits].bytes, 2 * per_row);
    }

    #[test]
    fn a_term_in_cells_beyond_the_windows_is_the_batch_and_the_rounding() {
        // A-F06-38. Window 1,024, a batch of 512 and a multiple of 256: 512 cells at one
        // sequence and at two.
        let cost = 327_680;
        let mut engine = stated();
        engine.buffers.push(sliding_term(Some(512), Some(256)));
        let bytes = |engine: &EngineEntry, sizing: &Sizing| {
            size(engine, "model.any", sizing)
                .unwrap()
                .last()
                .unwrap()
                .bytes
        };
        assert_eq!(bytes(&engine, &windowed(1_024, cost, 1)), 512 * cost);
        assert_eq!(bytes(&engine, &windowed(1_024, cost, 2)), 512 * cost);
        // 160 MiB: Gemma 4 12B's forty sliding layers of eight heads by 256.
        assert_eq!(512 * cost, 160 * 1_048_576);
        // Window 128: 640 cells at one (the batch, and 128 to round 640 up to 768), 512 at two.
        assert_eq!(bytes(&engine, &windowed(128, 24_576, 1)), 640 * 24_576);
        assert_eq!(bytes(&engine, &windowed(128, 24_576, 2)), 512 * 24_576);
        // Without a multiple nothing is rounded.
        let mut unrounded = stated();
        unrounded.buffers.push(sliding_term(Some(512), None));
        assert_eq!(bytes(&unrounded, &windowed(128, 24_576, 1)), 512 * 24_576);
        // Two sliding groups are each counted; a model with none pays nothing.
        let mut two = windowed(1_024, cost, 1);
        two.sliding.as_mut().unwrap().push(SlidingCache {
            window: 128,
            bytes_per_token: 24_576,
        });
        assert_eq!(bytes(&engine, &two), 512 * cost + 640 * 24_576);
        assert_eq!(bytes(&engine, &one(Some(1_000), Some(0))), 0);

        // A sliding group with no size: the term is a reason that names it.
        let mut no_size = windowed(1_024, cost, 1);
        no_size.sliding = None;
        let error = size(&engine, "model.any", &no_size).unwrap_err();
        assert_eq!(error.code, ReasonCode::BuffersUnknown);
        assert!(error.detail.contains("`sliding_batch`"), "{}", error.detail);
        assert!(error.detail.contains("sliding group"), "{}", error.detail);
        // The rounding alone, the cells beside another shape, a multiple of nought: no size.
        for wrong in [
            sliding_term(None, Some(256)),
            BufferTerm {
                gib: Some(1.0),
                ..sliding_term(Some(512), None)
            },
            BufferTerm {
                snapshots_per_sequence: Some(1),
                ..sliding_term(Some(512), Some(256))
            },
        ] {
            let mut engine = stated();
            engine.buffers.push(wrong);
            let error = size(&engine, "model.any", &windowed(1_024, cost, 1)).unwrap_err();
            assert!(error.detail.contains("not exactly one"), "{}", error.detail);
        }
        let mut nought = stated();
        nought.buffers.push(sliding_term(Some(512), Some(0)));
        let error = size(&nought, "model.any", &windowed(1_024, cost, 1)).unwrap_err();
        assert!(error.detail.contains("nought"), "{}", error.detail);
        // So many cells that no byte count holds them.
        let mut huge = stated();
        huge.buffers.push(sliding_term(Some(u64::MAX), None));
        let error = size(&huge, "model.any", &windowed(1_024, cost, 1)).unwrap_err();
        assert!(
            error.detail.contains("larger than a byte count"),
            "{}",
            error.detail
        );
    }

    #[test]
    fn an_engine_article_this_fire_cannot_read_is_said_to_be_unreadable() {
        // A release whose engine article states a basis outside the list: changed in memory.
        let mut articles = articles_with_buffers();
        let id = engine_ids(&articles).remove(0);
        for article in &mut articles {
            if article.id == id {
                let terms = article.meta.extra.get_mut("buffers").unwrap();
                terms[0]["basis"] = serde_json::json!("guessed");
            }
        }
        let engines = Engines::of(&articles);
        let EngineBuffers::Unreadable(reason) = engines.buffers(&id) else {
            panic!("the article does not fit the shape");
        };
        assert_eq!(reason.code, ReasonCode::BuffersUnknown);
        assert!(reason.detail.contains(&id), "{}", reason.detail);
    }
}
