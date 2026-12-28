// SPDX-License-Identifier: Apache-2.0
//! The four retrieval stages (spec F03, D-F03-32 … D-F03-36; KB design §9).
//!
//! The question at retrieval time is almost always "what applies to *this* machine in *this*
//! state", so structure does most of the work and text search does the rest:
//!
//! 1. **Filter** — `applies_to`, `slots`, `status`, with the reason for every rejection.
//! 2. **Structured lookup** — a warning code, an exit code or a log line against the `signals` of
//!    troubleshooting articles; a state against a guide's `decides`.
//! 3. **Lexical search** — BM25 over the sections of the filtered set only.
//! 4. **Budget** — about 900 tokens in two or three labelled snippets, cut at a section boundary.
//!
//! What comes out is [`Snippet`]s: labelled text, and nothing a caller can act on. Every
//! actionable value — a recipe id, an artifact, a host — comes from a typed field of a verified
//! index instead, so an article whose prose contains instructions changes nothing (D-F03-36).

use std::collections::BTreeMap;

use fire_types::kb::{ArticleEntry, ArticleType, FixSignal, Slot};

use crate::facts::Facts;
use crate::lexical::{LexicalIndex, SectionRef};
use crate::predicate::{Context, Truth, evaluate};
use crate::release::Release;

/// About how many tokens of knowledge-base text one brain call gets (KB design §9, stage 4).
pub const DEFAULT_TOKEN_BUDGET: u64 = 900;

/// How many snippets one brain call gets.
pub const DEFAULT_MAX_SNIPPETS: usize = 3;

/// What a filter is looking for.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// Only articles of these types. Empty means every type.
    pub types: Vec<ArticleType>,
    /// Only articles about this slot.
    pub slot: Option<Slot>,
    /// Include articles that are no longer offered (`deprecated`, `superseded`).
    pub include_retired: bool,
}

impl Filter {
    /// Articles of one type.
    pub fn of_type(article_type: ArticleType) -> Self {
        Self {
            types: vec![article_type],
            ..Self::default()
        }
    }

    /// Narrow to one modality slot.
    #[must_use]
    pub const fn for_slot(mut self, slot: Slot) -> Self {
        self.slot = Some(slot);
        self
    }
}

/// Why an article is not a candidate on this machine.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Rejection {
    /// The article.
    pub article: String,
    /// A stable code.
    pub code: &'static str,
    /// What to tell the user and write in the journal.
    pub detail: String,
}

/// What the filter found.
#[derive(Debug, Clone, Default)]
pub struct Candidates {
    /// The article ids that apply, in the release's order.
    pub articles: Vec<String>,
    /// Every article that did not, with the reason.
    pub rejected: Vec<Rejection>,
}

impl Candidates {
    /// Whether an article is a candidate.
    pub fn holds(&self, article: &str) -> bool {
        self.articles.iter().any(|id| id == article)
    }

    /// The reason one article was left out.
    pub fn why_not(&self, article: &str) -> Option<&Rejection> {
        self.rejected.iter().find(|entry| entry.article == article)
    }
}

/// Stage 1: which articles apply to this machine (spec F03, D-F03-32).
///
/// Only frontmatter is read — `applies_to`, `slots`, `status`. Body text is never read here, which
/// is half of why prose cannot change a decision.
pub fn filter(
    release: &Release,
    facts: &dyn Facts,
    filter: &Filter,
    context: &Context,
) -> Candidates {
    let mut found = Candidates::default();
    for article in release.articles() {
        if !filter.types.is_empty() && !filter.types.contains(&article.article_type) {
            continue;
        }
        if !filter.include_retired && !article.meta.status.is_offered() {
            found.rejected.push(Rejection {
                article: article.id.clone(),
                code: "KB_NOT_OFFERED",
                detail: format!("its status is `{}`", article.meta.status.as_str()),
            });
            continue;
        }
        if let Some(slot) = filter.slot
            && !article.meta.slots.is_empty()
            && !article.meta.slots.contains(&slot)
        {
            found.rejected.push(Rejection {
                article: article.id.clone(),
                code: "KB_OTHER_SLOT",
                detail: format!("it is not about the `{}` slot", slot.as_str()),
            });
            continue;
        }
        match &article.meta.applies_to {
            None => found.articles.push(article.id.clone()),
            Some(applies_to) => {
                let outcome = evaluate(applies_to, facts, context);
                match outcome.truth {
                    Truth::True => found.articles.push(article.id.clone()),
                    Truth::False => found.rejected.push(Rejection {
                        article: article.id.clone(),
                        code: "KB_DOES_NOT_APPLY",
                        detail: format!(
                            "its condition over {} does not hold on this machine",
                            list(&crate::predicate::facts_read(applies_to))
                        ),
                    }),
                    Truth::Unknown => found.rejected.push(Rejection {
                        article: article.id.clone(),
                        code: "KB_FACT_UNKNOWN",
                        detail: format!(
                            "this machine reports nothing for {}",
                            list(&outcome.unknown)
                        ),
                    }),
                }
            }
        }
    }
    found
}

fn list(items: &[String]) -> String {
    if items.is_empty() {
        "no fact".to_owned()
    } else {
        items.join(", ")
    }
}

/// What a failure looked like, for the structured lookup.
#[derive(Debug, Clone, Default)]
pub struct FailureSignal {
    /// A coded warning Fire raised.
    pub warning: Option<String>,
    /// The exit code of the step that failed.
    pub exit_code: Option<i64>,
    /// A line of captured output.
    pub log_line: Option<String>,
    /// The kind of step it happened in.
    pub step_kind: Option<String>,
}

/// Stage 2: the troubleshooting articles whose signals match a failure (spec F03, D-F03-32).
///
/// Exact, with no scoring: a coded warning matches its own code, a log line matches a declared
/// substring. This reads `signals` from the frontmatter and never the article's body.
pub fn fixes_for(release: &Release, signal: &FailureSignal) -> Vec<String> {
    let mut found = Vec::new();
    for article in release.articles() {
        if article.article_type != ArticleType::Fix || !article.meta.status.is_offered() {
            continue;
        }
        if article
            .meta
            .signals()
            .iter()
            .any(|declared| matches_signal(declared, signal))
        {
            found.push(article.id.clone());
        }
    }
    found
}

fn matches_signal(declared: &FixSignal, found: &FailureSignal) -> bool {
    if let Some(kind) = &declared.step_kind
        && found.step_kind.as_deref() != Some(kind.as_str())
    {
        return false;
    }
    let warning_matches = match (&declared.warning, &found.warning) {
        (Some(declared), Some(found)) => declared == found,
        (Some(_), None) => return false,
        (None, _) => true,
    };
    let log_matches = match (&declared.log_matches, &found.log_line) {
        (Some(declared), Some(found)) => found.to_lowercase().contains(&declared.to_lowercase()),
        (Some(_), None) => return false,
        (None, _) => true,
    };
    let code_matches = match (declared.exit_code, found.exit_code) {
        (Some(declared), Some(found)) => declared == found,
        (Some(_), None) => return false,
        (None, _) => true,
    };
    // A declared signal with nothing to match on is dropped by `signals()`, so at least one of
    // the three is a real test here.
    warning_matches && log_matches && code_matches
}

/// Stage 2: the decision guides for a state (`engine`, `model`, `quant`, `backend`, `residency`).
pub fn guides_that_decide(release: &Release, decides: &str) -> Vec<String> {
    release
        .articles()
        .iter()
        .filter(|article| article.article_type == ArticleType::Guide)
        .filter(|article| article.meta.status.is_offered())
        .filter(|article| article.meta.decides() == Some(decides))
        .map(|article| article.id.clone())
        .collect()
}

/// One piece of knowledge-base text, labelled with where it came from.
///
/// It is text and nothing else: no identifier a caller could act on, no path, no host, no recipe.
/// The caller renders the delimiters; this crate never builds a prompt (D-F03-35).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Snippet {
    /// Which article the text is from.
    pub article_id: String,
    /// The article's title, for display.
    pub title: String,
    /// The section's heading, or `None` for the article's `brief`.
    pub heading: Option<String>,
    /// The section's anchor, for a link.
    pub anchor: Option<String>,
    /// The text.
    pub text: String,
    /// Its token count, as the knowledge base counted it.
    pub tokens: u64,
    /// Whether this is the article's `brief` or one of its sections.
    pub kind: SnippetKind,
}

/// What a snippet is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SnippetKind {
    /// The article's `brief`: the first thing a brain and a user read.
    Brief,
    /// One H2 section of its body.
    Section,
}

/// What to retrieve.
#[derive(Debug, Clone)]
pub struct RetrieveRequest {
    /// The free-text query, for stage 3. Empty means briefs only.
    pub query: String,
    /// Which articles may be read at all.
    pub candidates: Vec<String>,
    /// At most this many tokens of text.
    pub token_budget: u64,
    /// At most this many snippets.
    pub max_snippets: usize,
}

impl RetrieveRequest {
    /// A request over a candidate set, with the default budget.
    pub fn new(candidates: Vec<String>) -> Self {
        Self {
            query: String::new(),
            candidates,
            token_budget: DEFAULT_TOKEN_BUDGET,
            max_snippets: DEFAULT_MAX_SNIPPETS,
        }
    }

    /// Asks a question of the filtered set.
    #[must_use]
    pub fn asking(mut self, query: impl Into<String>) -> Self {
        self.query = query.into();
        self
    }

    /// Changes the budget.
    #[must_use]
    pub const fn with_budget(mut self, tokens: u64, snippets: usize) -> Self {
        self.token_budget = tokens;
        self.max_snippets = snippets;
        self
    }
}

/// What retrieval returned.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Retrieved {
    /// The snippets, in the order they should be shown.
    pub snippets: Vec<Snippet>,
    /// Their token counts added up.
    pub tokens: u64,
    /// Articles that scored but did not fit. Named, so the user can ask for one.
    pub left_out: Vec<String>,
}

/// Stages 3 and 4: search the filtered set and cut it to the budget (spec F03, D-F03-32).
///
/// First the `brief` of each top candidate, then the best-scoring sections. A section that does
/// not fit the remaining budget is **left out whole**, never truncated mid-sentence, so a reader
/// always gets a complete thought from one named article.
pub fn retrieve(release: &Release, index: &LexicalIndex, request: &RetrieveRequest) -> Retrieved {
    let by_id: BTreeMap<&str, &ArticleEntry> = release
        .articles()
        .iter()
        .map(|article| (article.id.as_str(), article))
        .collect();
    let allowed = |article: &str| request.candidates.iter().any(|id| id == article);

    let mut wanted: Vec<SectionRef> = Vec::new();
    if request.query.trim().is_empty() {
        // No question: the briefs of the candidates, in the release's order.
        for id in &request.candidates {
            wanted.push(SectionRef {
                article: id.clone(),
                section: None,
            });
        }
    } else {
        let hits = index.search(&request.query, &allowed, request.max_snippets * 4);
        // The brief of the best-scoring article comes first: it is what the article is about.
        if let Some(best) = hits.first() {
            wanted.push(SectionRef {
                article: best.at.article.clone(),
                section: None,
            });
        }
        for hit in hits {
            wanted.push(hit.at);
        }
    }

    let mut snippets = Vec::new();
    let mut left_out = Vec::new();
    let mut used = 0u64;
    let mut seen: Vec<SectionRef> = Vec::new();
    for at in wanted {
        if snippets.len() >= request.max_snippets {
            note(&mut left_out, &at.article);
            continue;
        }
        if seen.contains(&at) || !allowed(&at.article) {
            continue;
        }
        let Some(article) = by_id.get(at.article.as_str()) else {
            continue;
        };
        let Some(snippet) = snippet_of(article, &at) else {
            continue;
        };
        // Cut at a section boundary: a section that does not fit is left out whole.
        if used + snippet.tokens > request.token_budget {
            note(&mut left_out, &at.article);
            continue;
        }
        used += snippet.tokens;
        seen.push(at);
        snippets.push(snippet);
    }
    Retrieved {
        snippets,
        tokens: used,
        left_out,
    }
}

fn note(left_out: &mut Vec<String>, article: &str) {
    if !left_out.iter().any(|id| id == article) {
        left_out.push(article.to_owned());
    }
}

fn snippet_of(article: &ArticleEntry, at: &SectionRef) -> Option<Snippet> {
    match at.section {
        None => article.meta.brief.as_ref().map(|brief| Snippet {
            article_id: article.id.clone(),
            title: article.meta.title.clone(),
            heading: None,
            anchor: None,
            text: brief.clone(),
            tokens: article.brief_tokens,
            kind: SnippetKind::Brief,
        }),
        Some(number) => article.sections.get(number).map(|section| Snippet {
            article_id: article.id.clone(),
            title: article.meta.title.clone(),
            heading: Some(section.heading.clone()),
            anchor: Some(section.anchor.clone()),
            text: section.text.clone(),
            tokens: section.tokens,
            kind: SnippetKind::Section,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::JsonFacts;
    use crate::release::Release;
    use crate::test_support::{BundleBuilder, sample_files};
    use fire_types::kb::BundleManifest;
    use serde_json::json;
    use std::sync::Arc;

    fn release() -> Arc<Release> {
        let bundle = BundleBuilder::new().build();
        let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes)
            .unwrap_or_else(|error| panic!("{error}"));
        Release::load(manifest, bundle.manifest_sha256.clone(), &sample_files())
            .unwrap_or_else(|error| panic!("{error}"))
    }

    fn linux() -> JsonFacts {
        JsonFacts::new(json!({ "os": { "family": "linux" } }))
    }

    #[test]
    fn the_filter_keeps_what_applies_and_says_why_it_dropped_the_rest() {
        let release = release();
        let found = filter(
            &release,
            &linux(),
            &Filter::of_type(ArticleType::Engine),
            &Context::default(),
        );
        assert!(found.holds("engine.example"));
        assert!(!found.holds("engine.other"), "it is for another system");
        assert!(!found.holds("engine.retired"), "it is deprecated");

        assert_eq!(
            found.why_not("engine.other").map(|why| why.code),
            Some("KB_DOES_NOT_APPLY")
        );
        assert!(
            found
                .why_not("engine.other")
                .is_some_and(|why| why.detail.contains("os.family"))
        );
        assert_eq!(
            found.why_not("engine.retired").map(|why| why.code),
            Some("KB_NOT_OFFERED")
        );
    }

    #[test]
    fn a_machine_that_reports_nothing_gets_a_different_reason() {
        let release = release();
        let nothing = JsonFacts::new(json!({}));
        let found = filter(
            &release,
            &nothing,
            &Filter::of_type(ArticleType::Engine),
            &Context::default(),
        );
        assert!(!found.holds("engine.example"));
        assert_eq!(
            found.why_not("engine.example").map(|why| why.code),
            Some("KB_FACT_UNKNOWN")
        );
    }

    #[test]
    fn the_structured_lookup_finds_a_failure_by_its_signals() {
        let release = release();
        let by_warning = fixes_for(
            &release,
            &FailureSignal {
                warning: Some("EXAMPLE_WARNING".to_owned()),
                ..FailureSignal::default()
            },
        );
        assert_eq!(by_warning, vec!["fix.example-problem".to_owned()]);

        let by_log = fixes_for(
            &release,
            &FailureSignal {
                log_line: Some("the server printed an EXAMPLE FAILURE here".to_owned()),
                ..FailureSignal::default()
            },
        );
        assert_eq!(by_log, vec!["fix.example-problem".to_owned()]);

        let by_code = fixes_for(
            &release,
            &FailureSignal {
                exit_code: Some(3),
                step_kind: Some("run".to_owned()),
                ..FailureSignal::default()
            },
        );
        assert_eq!(by_code, vec!["fix.example-problem".to_owned()]);

        let nothing = fixes_for(
            &release,
            &FailureSignal {
                warning: Some("ANOTHER_WARNING".to_owned()),
                ..FailureSignal::default()
            },
        );
        assert_eq!(nothing.len(), 0);

        // The wrong step kind does not match, even with the right exit code.
        let wrong_kind = fixes_for(
            &release,
            &FailureSignal {
                exit_code: Some(3),
                step_kind: Some("fetch".to_owned()),
                ..FailureSignal::default()
            },
        );
        assert_eq!(wrong_kind.len(), 0);
    }

    #[test]
    fn a_guide_is_found_by_what_it_decides() {
        let release = release();
        assert_eq!(
            guides_that_decide(&release, "engine"),
            vec!["guide.example-guide".to_owned()]
        );
        assert_eq!(guides_that_decide(&release, "quant").len(), 0);
    }

    #[test]
    fn retrieval_stays_inside_the_budget_and_cuts_at_a_section_boundary() {
        let release = release();
        let index = LexicalIndex::build(&release);
        let candidates = vec![
            "engine.example".to_owned(),
            "fix.example-problem".to_owned(),
        ];

        let found = retrieve(
            &release,
            &index,
            &RetrieveRequest::new(candidates.clone()).asking("reinstall the engine"),
        );
        assert_ne!(found.snippets.len(), 0);
        assert!(found.snippets.len() <= DEFAULT_MAX_SNIPPETS);
        assert!(found.tokens <= DEFAULT_TOKEN_BUDGET);
        for snippet in &found.snippets {
            assert!(candidates.contains(&snippet.article_id));
            assert_ne!(snippet.title.len(), 0);
        }
        assert_eq!(found.snippets[0].kind, SnippetKind::Brief);

        // A budget of almost nothing leaves whole sections out and names them.
        let tight = retrieve(
            &release,
            &index,
            &RetrieveRequest::new(candidates)
                .asking("reinstall the engine")
                .with_budget(12, 3),
        );
        assert!(tight.tokens <= 12);
        assert_ne!(tight.left_out.len(), 0);
        for snippet in &tight.snippets {
            assert!(snippet.tokens <= 12, "no snippet is cut in half");
        }
    }

    #[test]
    fn with_no_question_the_briefs_of_the_candidates_come_back() {
        let release = release();
        let index = LexicalIndex::build(&release);
        let found = retrieve(
            &release,
            &index,
            &RetrieveRequest::new(vec![
                "engine.example".to_owned(),
                "guide.example-guide".to_owned(),
            ]),
        );
        assert_eq!(found.snippets.len(), 2);
        assert!(
            found
                .snippets
                .iter()
                .all(|snippet| snippet.kind == SnippetKind::Brief)
        );
    }

    #[test]
    fn nothing_outside_the_candidate_set_is_ever_returned() {
        let release = release();
        let index = LexicalIndex::build(&release);
        let found = retrieve(
            &release,
            &index,
            &RetrieveRequest::new(vec!["engine.example".to_owned()])
                .asking("graphics card memory windows"),
        );
        assert!(
            found
                .snippets
                .iter()
                .all(|snippet| snippet.article_id == "engine.example")
        );

        let none = retrieve(
            &release,
            &index,
            &RetrieveRequest::new(Vec::new()).asking("engine"),
        );
        assert_eq!(none.snippets.len(), 0);
        assert_eq!(none.tokens, 0);
    }
}
