// SPDX-License-Identifier: Apache-2.0
//! The brains' knowledge source, over the signed release the knowledge-base client holds
//! (spec F07).
//!
//! `fire-brain` and `fire-kb` are peers and neither depends on the other: one knows what a brain
//! needs to be asked, the other owns the trust boundary. This is the only place that knows both,
//! so the adapter lives here rather than in either crate.
//!
//! The two crates each settle on a shape for the compiled knowledge base, and the names do not line
//! up: the client's indices are flat files of `{index, items}`, while the brains read
//! `brains/catalogue.json` and `providers/capabilities.json` with their entries under a name of
//! their own. This adapter is where that is reconciled, by rewrapping the entries, so that neither
//! crate has to carry the other's spelling.

use fire_brain::knowledge::compiled;
use fire_brain::{KnowledgeError, KnowledgeSource, PromptTemplate, Snippet};
use fire_kb::{Kb, RetrieveRequest};
use fire_types::RunState;
use serde_json::Value;

/// One of the release's typed indices, as the shared reader takes it.
///
/// The reader works on the compiled JSON so that this binary and `--kb-source` cannot drift
/// apart; an index the client has already parsed is turned back into it rather than read twice.
fn index<T: serde::Serialize>(parsed: &T) -> Result<Value, KnowledgeError> {
    serde_json::to_value(parsed).map_err(|error| KnowledgeError::Malformed {
        what: "a compiled index of the release".to_owned(),
        reason: error.to_string(),
    })
}

/// The knowledge the brains read, from a verified release on disk.
///
/// It owns its client handle, because a knowledge source is handed to a brain as a boxed trait
/// object that outlives the call that built it.
pub(crate) struct ReleaseKnowledge {
    kb: Kb,
}

impl ReleaseKnowledge {
    /// Reads from the release this handle holds.
    pub(crate) const fn new(kb: Kb) -> Self {
        Self { kb }
    }

    /// The release, or the client's own error when none has been accepted.
    fn release(&self) -> Result<&fire_kb::Release, KnowledgeError> {
        self.kb
            .release()
            .map(std::convert::AsRef::as_ref)
            .map_err(|error| KnowledgeError::Unreadable {
                what: "the knowledge base on disk".to_owned(),
                reason: error.to_string(),
            })
    }
}

impl KnowledgeSource for ReleaseKnowledge {
    fn brains(&self) -> Result<Value, KnowledgeError> {
        Ok(compiled::brains(&index(self.release()?.brains())?))
    }

    fn providers(&self) -> Result<Value, KnowledgeError> {
        Ok(compiled::providers(&index(self.release()?.providers())?))
    }

    fn prompt(&self, state: RunState) -> Result<PromptTemplate, KnowledgeError> {
        compiled::prompt(&index(self.release()?.prompts())?, state)
    }

    fn retrieve(&self, query: &str, k: u8) -> Result<Vec<Snippet>, KnowledgeError> {
        let release = self.release()?;
        // Every offered article is a candidate. Narrowing by machine profile is the run's job
        // (F09), and this call happens while a brain is being chosen, before there is a run.
        let candidates: Vec<String> = release
            .articles()
            .iter()
            .filter(|article| article.meta.status.is_offered())
            .map(|article| article.id.clone())
            .collect();
        let request = RetrieveRequest::new(candidates)
            .asking(query)
            .with_budget(fire_kb::retrieve::DEFAULT_TOKEN_BUDGET, usize::from(k));
        let found = self
            .kb
            .retrieve(&request)
            .map_err(|error| KnowledgeError::Unreadable {
                what: "the knowledge base's retrieval".to_owned(),
                reason: error.to_string(),
            })?;
        Ok(found.snippets.into_iter().map(snippet).collect())
    }
}

/// One snippet, in the shape the brains read.
///
/// The client leaves the heading and the anchor empty for an article's `brief`, which has
/// neither; the brains' shape has no way to say "none", so the empty string stands for it, as it
/// does everywhere else a heading is missing.
fn snippet(found: fire_kb::retrieve::Snippet) -> Snippet {
    Snippet {
        article_id: found.article_id,
        title: found.title,
        heading: found.heading.unwrap_or_default(),
        anchor: found.anchor.unwrap_or_default(),
        text: found.text,
        tokens: usize::try_from(found.tokens).unwrap_or(usize::MAX),
        kind: serde_json::to_value(found.kind)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default(),
    }
}
