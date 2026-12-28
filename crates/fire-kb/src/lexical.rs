// SPDX-License-Identifier: Apache-2.0
//! The lexical index: BM25 over the sections of a release (spec F03, D-F03-33).
//!
//! It is a **cache**, never state. It lives under `kb/index/<manifest sha256>/lexical.json`, it is
//! rebuilt when the manifest hash changes, and a file that does not parse or does not match the
//! release is rebuilt silently: a cache is never a reason to refuse knowledge.
//!
//! There are no embeddings and no vector store in v1. At a few hundred to a few thousand sections,
//! BM25 over the **filtered** set is enough, and it is explainable, which matters more here than
//! recall.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{KbError, Result};
use crate::release::Release;

/// BM25's term-frequency saturation.
const K1: f64 = 1.2;
/// BM25's length normalisation.
const B: f64 = 0.75;

/// Which section of which article a posting is about.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SectionRef {
    /// The article's id.
    pub article: String,
    /// Which section of its body, counting from zero. `None` is the article's `brief`.
    pub section: Option<usize>,
}

/// One scored section.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// Where the text is.
    pub at: SectionRef,
    /// Its BM25 score.
    pub score: f64,
}

/// The cached index.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LexicalIndex {
    /// The manifest hash the index was built from, so a stale cache is recognised.
    pub manifest_sha256: String,
    /// Every indexed passage, in a fixed order.
    pub passages: Vec<SectionRef>,
    /// How many terms each passage holds.
    pub lengths: Vec<u32>,
    /// term → (passage number, how often it appears).
    pub postings: BTreeMap<String, Vec<(u32, u32)>>,
}

impl LexicalIndex {
    /// Builds the index over every article's `brief` and sections.
    pub fn build(release: &Release) -> Self {
        let mut index = Self {
            manifest_sha256: release.manifest_sha256().to_owned(),
            ..Self::default()
        };
        for article in release.articles() {
            if let Some(brief) = &article.meta.brief {
                index.add(
                    SectionRef {
                        article: article.id.clone(),
                        section: None,
                    },
                    &[
                        brief.as_str(),
                        &article.meta.title,
                        &article.meta.aliases.join(" "),
                    ],
                );
            }
            for (number, section) in article.sections.iter().enumerate() {
                index.add(
                    SectionRef {
                        article: article.id.clone(),
                        section: Some(number),
                    },
                    &[section.heading.as_str(), section.text.as_str()],
                );
            }
        }
        index
    }

    fn add(&mut self, at: SectionRef, parts: &[&str]) {
        let passage = u32::try_from(self.passages.len()).unwrap_or(u32::MAX);
        let mut counts: BTreeMap<String, u32> = BTreeMap::new();
        let mut length = 0u32;
        for part in parts {
            for term in tokenise(part) {
                *counts.entry(term).or_default() += 1;
                length += 1;
            }
        }
        for (term, count) in counts {
            self.postings
                .entry(term)
                .or_default()
                .push((passage, count));
        }
        self.passages.push(at);
        self.lengths.push(length);
    }

    /// How many passages the index holds.
    pub fn len(&self) -> usize {
        self.passages.len()
    }

    /// Whether the index holds nothing.
    pub fn is_empty(&self) -> bool {
        self.passages.is_empty()
    }

    /// The best-scoring passages for a query, highest first.
    ///
    /// `allowed` keeps the search inside the filtered candidate set: a brain never sees text from
    /// an article that does not apply to this machine (spec F03, D-F03-32, stage 3).
    pub fn search(&self, query: &str, allowed: &dyn Fn(&str) -> bool, limit: usize) -> Vec<Hit> {
        let terms = tokenise(query);
        if terms.is_empty() || self.passages.is_empty() {
            return Vec::new();
        }
        // The statistics are over the **filtered** set, not the whole release (KB design §9).
        // That is what makes an article outside the candidate set weigh nothing at all: its text
        // cannot shift another article's score, so prose it carries changes no ranking.
        let inside: Vec<bool> = self
            .passages
            .iter()
            .map(|at| allowed(&at.article))
            .collect();
        let count = inside.iter().filter(|allowed| **allowed).count();
        if count == 0 {
            return Vec::new();
        }
        // A corpus of a few thousand passages is nowhere near where a count stops fitting a
        // double exactly; the figures below are weights, not accounting.
        #[allow(clippy::cast_precision_loss)]
        let total = count as f64;
        let length_of = |passage: usize| -> f64 {
            self.lengths
                .get(passage)
                .map_or(0.0, |length| f64::from(*length))
        };
        let average: f64 = inside
            .iter()
            .enumerate()
            .filter(|(_, allowed)| **allowed)
            .map(|(passage, _)| length_of(passage))
            .sum::<f64>()
            / total;

        let mut scores: BTreeMap<u32, f64> = BTreeMap::new();
        for term in &terms {
            let Some(postings) = self.postings.get(term) else {
                continue;
            };
            let here: Vec<&(u32, u32)> = postings
                .iter()
                .filter(|(passage, _)| inside.get(*passage as usize).copied().unwrap_or(false))
                .collect();
            if here.is_empty() {
                continue;
            }
            #[allow(clippy::cast_precision_loss)]
            let documents = here.len() as f64;
            // The BM25 inverse document frequency, in the form that stays positive.
            let idf = ((total - documents + 0.5) / (documents + 0.5) + 1.0).ln();
            for (passage, count) in here {
                let length = length_of(*passage as usize);
                let frequency = f64::from(*count);
                let normalised = frequency * (K1 + 1.0)
                    / (frequency + K1 * (1.0 - B + B * length / average.max(1.0)));
                *scores.entry(*passage).or_default() += idf * normalised;
            }
        }

        let mut hits: Vec<Hit> = scores
            .into_iter()
            .filter_map(|(passage, score)| {
                self.passages.get(passage as usize).map(|at| Hit {
                    at: at.clone(),
                    score,
                })
            })
            .collect();
        // Highest score first; ties by article and section, so a result set is reproducible.
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.at.cmp(&right.at))
        });
        hits.truncate(limit);
        hits
    }

    /// Reads the cache, or builds and writes it.
    ///
    /// A cache that does not parse, or that was built from another release, is rebuilt rather than
    /// reported: knowledge is never withheld because a disposable file went wrong.
    pub fn load_or_build(release: &Release, cache: &Path) -> Result<Self> {
        if let Ok(bytes) = std::fs::read(cache)
            && let Ok(index) = serde_json::from_slice::<Self>(&bytes)
            && index.manifest_sha256 == release.manifest_sha256()
            && index.passages.len() == index.lengths.len()
        {
            return Ok(index);
        }
        let index = Self::build(release);
        index.save(cache)?;
        Ok(index)
    }

    /// Writes the cache, creating its folder.
    pub fn save(&self, cache: &Path) -> Result<()> {
        if let Some(parent) = cache.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| KbError::io("create", parent, error))?;
        }
        let bytes = serde_json::to_vec(self).map_err(|error| {
            KbError::io(
                "write",
                cache,
                std::io::Error::new(std::io::ErrorKind::InvalidData, error),
            )
        })?;
        std::fs::write(cache, bytes).map_err(|error| KbError::io("write", cache, error))
    }
}

/// Splits text into terms.
///
/// Lower case, split on anything that is not a letter, a digit, `-`, `_`, `.` or `+`, so `cuda12`,
/// `q4-k-m` and `c++` survive as one term. No stemming and no stop-word list: the corpus is small,
/// the queries are technical, and both would make a result harder to explain.
pub fn tokenise(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for character in text.chars() {
        if character.is_alphanumeric()
            || character == '-'
            || character == '_'
            || character == '.'
            || character == '+'
        {
            current.extend(character.to_lowercase());
        } else if !current.is_empty() {
            push_term(&mut out, &std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        push_term(&mut out, &current);
    }
    out
}

fn push_term(out: &mut Vec<String>, term: &str) {
    // A term of one character carries no signal and matches everything.
    let trimmed = term.trim_matches(|c| c == '.' || c == '-' || c == '_');
    if trimmed.chars().count() > 1 {
        out.push(trimmed.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::Release;
    use crate::test_support::{BundleBuilder, sample_files};
    use fire_types::kb::BundleManifest;

    fn release() -> std::sync::Arc<Release> {
        let bundle = BundleBuilder::new().build();
        let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes)
            .unwrap_or_else(|error| panic!("{error}"));
        Release::load(manifest, bundle.manifest_sha256.clone(), &sample_files())
            .unwrap_or_else(|error| panic!("{error}"))
    }

    fn anything(_: &str) -> bool {
        true
    }

    #[test]
    fn splits_text_the_way_technical_words_need() {
        assert_eq!(
            tokenise("Use CUDA12 with q4-k-m"),
            ["use", "cuda12", "with", "q4-k-m"]
        );
        assert_eq!(tokenise("C++ and c"), ["c++", "and"]);
        assert_eq!(
            tokenise("engine.example/install"),
            ["engine.example", "install"]
        );
        assert_eq!(tokenise("  "), Vec::<String>::new());
        assert_eq!(
            tokenise("a-"),
            Vec::<String>::new(),
            "one letter is no signal"
        );
    }

    #[test]
    fn finds_the_article_a_query_is_about() {
        let release = release();
        let index = LexicalIndex::build(&release);
        assert!(index.len() > 5);
        assert_ne!(index.len(), 0);

        let hits = index.search("graphics card memory", &anything, 5);
        assert_ne!(hits.len(), 0);
        assert_eq!(hits[0].at.article, "engine.other");

        let hits = index.search("reinstall the engine", &anything, 5);
        assert_eq!(hits[0].at.article, "fix.example-problem");
    }

    #[test]
    fn the_search_stays_inside_the_filtered_set() {
        let release = release();
        let index = LexicalIndex::build(&release);
        let only_example = |article: &str| article == "engine.example";

        let hits = index.search("graphics card memory", &only_example, 5);
        assert!(
            hits.iter().all(|hit| hit.at.article == "engine.example"),
            "a brain never sees text from an article that does not apply"
        );
        let none = |_: &str| false;
        assert_eq!(index.search("engine", &none, 5).len(), 0);
    }

    #[test]
    fn a_query_with_no_terms_or_no_match_returns_nothing() {
        let release = release();
        let index = LexicalIndex::build(&release);
        assert_eq!(index.search("", &anything, 5).len(), 0);
        assert_eq!(index.search("   ", &anything, 5).len(), 0);
        assert_eq!(
            index
                .search("zzzzzz nothingmatchesthis", &anything, 5)
                .len(),
            0
        );
    }

    #[test]
    fn the_result_order_is_reproducible() {
        let release = release();
        let index = LexicalIndex::build(&release);
        let first = index.search("engine machine", &anything, 10);
        let again = index.search("engine machine", &anything, 10);
        assert_eq!(first.len(), again.len());
        for (left, right) in first.iter().zip(&again) {
            assert_eq!(left.at, right.at);
            assert!((left.score - right.score).abs() < f64::EPSILON);
        }
    }

    #[test]
    fn the_cache_is_written_reused_and_rebuilt() {
        let release = release();
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let cache = dir.path().join("sha").join("lexical.json");

        let built =
            LexicalIndex::load_or_build(&release, &cache).unwrap_or_else(|error| panic!("{error}"));
        assert!(cache.is_file());
        assert_eq!(built.manifest_sha256, release.manifest_sha256());

        let reused =
            LexicalIndex::load_or_build(&release, &cache).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(reused.len(), built.len());

        // A corrupted cache is rebuilt rather than reported.
        std::fs::write(&cache, b"not json at all").unwrap_or_else(|error| panic!("{error}"));
        let rebuilt =
            LexicalIndex::load_or_build(&release, &cache).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(rebuilt.len(), built.len());

        // A cache from another release is rebuilt too.
        let mut stale = rebuilt.clone();
        stale.manifest_sha256 = "another release".to_owned();
        stale.save(&cache).unwrap_or_else(|error| panic!("{error}"));
        let fresh =
            LexicalIndex::load_or_build(&release, &cache).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(fresh.manifest_sha256, release.manifest_sha256());
    }
}
