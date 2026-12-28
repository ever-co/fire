// SPDX-License-Identifier: Apache-2.0
//! Where this crate gets knowledge (spec F07, D-F07-16).
//!
//! A small trait of this crate, not F03's client, so the brains compile and are tested on their
//! own; the command line wires the knowledge-base client to it. Nothing here parses the knowledge
//! base's source format: the client compiles it, and this crate reads the compiled JSON as data.

use std::fs;
use std::path::{Path, PathBuf};

use fire_types::RunState;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::context::PromptTemplate;

/// A labelled piece of a knowledge-base article: text, and never an instruction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    /// The article it came from.
    pub article_id: String,
    /// The article's title.
    pub title: String,
    /// The section's heading.
    pub heading: String,
    /// The anchor of that section.
    pub anchor: String,
    /// The text itself.
    pub text: String,
    /// How many tokens it was counted as.
    pub tokens: usize,
    /// What kind of article it is.
    pub kind: String,
}

/// Why knowledge was not available.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KnowledgeError {
    /// There is no knowledge base to read.
    #[error("no knowledge base is available: {reason}")]
    NotAvailable {
        /// What is missing, in one sentence.
        reason: String,
    },
    /// A file the knowledge base should carry is not there.
    #[error("the knowledge base has no {what}")]
    Missing {
        /// Which file.
        what: String,
    },
    /// A file is there and cannot be read.
    #[error("{what} cannot be read: {reason}")]
    Unreadable {
        /// Which file.
        what: String,
        /// Why.
        reason: String,
    },
    /// A file is there and is not what it should be.
    #[error("{what} is not in the shape Fire expects: {reason}")]
    Malformed {
        /// Which file.
        what: String,
        /// Why.
        reason: String,
    },
}

/// The knowledge one call and one brain card need.
pub trait KnowledgeSource {
    /// The brain catalogue, as the knowledge base compiled it.
    fn brains(&self) -> Result<Value, KnowledgeError>;
    /// The per-provider, per-model capability table.
    fn providers(&self) -> Result<Value, KnowledgeError>;
    /// The prompt template for one state.
    fn prompt(&self, state: RunState) -> Result<PromptTemplate, KnowledgeError>;
    /// Snippets for a query, already filtered to what applies to this machine.
    fn retrieve(&self, query: &str, k: u8) -> Result<Vec<Snippet>, KnowledgeError>;
}

/// The name of the state as the compiled prompt files use it.
fn prompt_file(state: RunState) -> String {
    format!("prompts/{}.json", state_name(state).to_lowercase())
}

/// The state as the knowledge base writes it, which is in capitals.
fn state_name(state: RunState) -> String {
    serde_json::to_value(state)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Reading the knowledge base's compiled indices.
///
/// The knowledge base compiles one flat file per index, each an envelope of `{index, items}` or
/// of named lists. This crate reads a shape of its own, settled before the compiler existed, so
/// the two have to be reconciled somewhere; it happens here, once, so that every caller — the
/// binary reading a verified release, and `--kb-source` reading an unpacked one — agrees about
/// what a compiled knowledge base looks like.
pub mod compiled {
    use serde_json::{Value, json};

    use super::{KnowledgeError, PromptTemplate, RunState, state_name};

    /// The brain catalogue, from `index/brains.json`.
    pub fn brains(index: &Value) -> Value {
        json!({ "brains": index.get("items").cloned().unwrap_or_else(|| json!([])) })
    }

    /// The capability table, from `index/providers.json`.
    pub fn providers(index: &Value) -> Value {
        json!({ "providers": index.get("items").cloned().unwrap_or_else(|| json!([])) })
    }

    /// One state's prompt template, from `index/prompts.json`.
    ///
    /// A template is found by the state its frontmatter names, not by a file name, because the
    /// knowledge base is free to call its files what it likes.
    pub fn prompt(index: &Value, state: RunState) -> Result<PromptTemplate, KnowledgeError> {
        let wanted = state_name(state);
        let found = index
            .get("prompts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|entry| {
                entry
                    .get("meta")
                    .and_then(|meta| meta.get("state"))
                    .and_then(Value::as_str)
                    .is_some_and(|found| found.eq_ignore_ascii_case(&wanted))
            });
        let Some(entry) = found else {
            return Err(KnowledgeError::Missing {
                what: format!("a prompt template for the {wanted} state"),
            });
        };
        let meta = |name: &str| entry.get("meta").and_then(|meta| meta.get(name));
        let text = |name: &str| {
            meta(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        Ok(PromptTemplate {
            id: text("id"),
            state: text("state"),
            placeholders: meta("placeholders")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            max_tokens: meta("max_tokens")
                .and_then(Value::as_u64)
                .and_then(|tokens| usize::try_from(tokens).ok()),
            body: entry
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        })
    }
}

/// A compiled knowledge base in a folder.
///
/// This is what `--kb-source <dir>` reads: a release's `index/` folder as the client unpacks it,
/// so a contributor can point the brains at a knowledge base they compiled themselves without a
/// signed bundle or a state root. Where an index file is absent it falls back to the shape this
/// crate's own fixtures use, which predates the compiler.
#[derive(Debug, Clone)]
pub struct JsonSource {
    root: PathBuf,
}

impl JsonSource {
    /// Reads a compiled knowledge base from this folder.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The folder it reads.
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn read(&self, what: &str) -> Result<Value, KnowledgeError> {
        let path = self.root.join(what);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(KnowledgeError::Missing {
                    what: what.to_owned(),
                });
            }
            Err(error) => {
                return Err(KnowledgeError::Unreadable {
                    what: what.to_owned(),
                    reason: error.to_string(),
                });
            }
        };
        serde_json::from_slice(&bytes).map_err(|error| KnowledgeError::Malformed {
            what: what.to_owned(),
            reason: error.to_string(),
        })
    }
}

impl JsonSource {
    /// Reads `what`, or `None` when the folder does not hold it.
    ///
    /// Only an absent file falls through to the other layout; a file that is there and cannot be
    /// read or parsed is reported, because that is a broken knowledge base and not a folder in a
    /// different shape.
    fn optional(&self, what: &str) -> Result<Option<Value>, KnowledgeError> {
        match self.read(what) {
            Ok(value) => Ok(Some(value)),
            Err(KnowledgeError::Missing { .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl KnowledgeSource for JsonSource {
    fn brains(&self) -> Result<Value, KnowledgeError> {
        match self.optional("brains.json")? {
            Some(index) => Ok(compiled::brains(&index)),
            None => self.read("brains/catalogue.json"),
        }
    }

    fn providers(&self) -> Result<Value, KnowledgeError> {
        match self.optional("providers.json")? {
            Some(index) => Ok(compiled::providers(&index)),
            None => self.read("providers/capabilities.json"),
        }
    }

    fn prompt(&self, state: RunState) -> Result<PromptTemplate, KnowledgeError> {
        if let Some(index) = self.optional("prompts.json")? {
            return compiled::prompt(&index, state);
        }
        let what = prompt_file(state);
        let value = self.read(&what)?;
        serde_json::from_value(value).map_err(|error| KnowledgeError::Malformed {
            what,
            reason: error.to_string(),
        })
    }

    fn retrieve(&self, query: &str, k: u8) -> Result<Vec<Snippet>, KnowledgeError> {
        // Retrieval is F03's: filter, structured lookup, lexical search, budget. A compiled
        // folder carries a recorded answer set for development and tests, and nothing else.
        let value = match self.read("snippets.json") {
            Ok(value) => value,
            Err(KnowledgeError::Missing { .. }) => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let all: Vec<Snippet> =
            serde_json::from_value(value).map_err(|error| KnowledgeError::Malformed {
                what: "snippets.json".to_owned(),
                reason: error.to_string(),
            })?;
        let query = query.to_lowercase();
        let mut found: Vec<Snippet> = all
            .into_iter()
            .filter(|snippet| {
                query.is_empty()
                    || snippet.text.to_lowercase().contains(&query)
                    || snippet.title.to_lowercase().contains(&query)
            })
            .collect();
        found.truncate(usize::from(k));
        Ok(found)
    }
}

/// Knowledge held in memory, for tests and for a caller that already has the documents.
#[derive(Debug, Clone, Default)]
pub struct StaticSource {
    brains: Option<Value>,
    providers: Option<Value>,
    prompts: Vec<(RunState, PromptTemplate)>,
    snippets: Vec<Snippet>,
}

impl StaticSource {
    /// Nothing is known yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Holds this brain catalogue.
    #[must_use]
    pub fn with_brains(mut self, brains: Value) -> Self {
        self.brains = Some(brains);
        self
    }

    /// Holds this capability table.
    #[must_use]
    pub fn with_providers(mut self, providers: Value) -> Self {
        self.providers = Some(providers);
        self
    }

    /// Holds this prompt for that state.
    #[must_use]
    pub fn with_prompt(mut self, state: RunState, prompt: PromptTemplate) -> Self {
        self.prompts.push((state, prompt));
        self
    }

    /// Holds these snippets, which every query returns.
    #[must_use]
    pub fn with_snippets(mut self, snippets: Vec<Snippet>) -> Self {
        self.snippets = snippets;
        self
    }
}

impl KnowledgeSource for StaticSource {
    fn brains(&self) -> Result<Value, KnowledgeError> {
        self.brains.clone().ok_or_else(|| KnowledgeError::Missing {
            what: "brains/catalogue.json".to_owned(),
        })
    }

    fn providers(&self) -> Result<Value, KnowledgeError> {
        self.providers
            .clone()
            .ok_or_else(|| KnowledgeError::Missing {
                what: "providers/capabilities.json".to_owned(),
            })
    }

    fn prompt(&self, state: RunState) -> Result<PromptTemplate, KnowledgeError> {
        self.prompts
            .iter()
            .find(|(held, _)| *held == state)
            .map(|(_, prompt)| prompt.clone())
            .ok_or_else(|| KnowledgeError::Missing {
                what: prompt_file(state),
            })
    }

    fn retrieve(&self, _query: &str, k: u8) -> Result<Vec<Snippet>, KnowledgeError> {
        let mut found = self.snippets.clone();
        found.truncate(usize::from(k));
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn snippet(text: &str) -> Snippet {
        Snippet {
            article_id: "engine.one".to_owned(),
            title: "An engine".to_owned(),
            heading: "Limits".to_owned(),
            anchor: "limits".to_owned(),
            text: text.to_owned(),
            tokens: 10,
            kind: "engine".to_owned(),
        }
    }

    #[test]
    fn a_folder_is_read_as_data() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir_all(folder.path().join("brains")).unwrap();
        fs::write(
            folder.path().join("brains/catalogue.json"),
            json!({ "brains": [] }).to_string(),
        )
        .unwrap();
        let source = JsonSource::new(folder.path());
        assert_eq!(source.brains().unwrap(), json!({ "brains": [] }));
        assert!(matches!(
            source.providers(),
            Err(KnowledgeError::Missing { .. })
        ));
        assert_eq!(source.root(), folder.path());
    }

    #[test]
    fn a_damaged_file_is_a_typed_error_and_never_a_default() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir_all(folder.path().join("brains")).unwrap();
        fs::write(folder.path().join("brains/catalogue.json"), "{ not json").unwrap();
        assert!(matches!(
            JsonSource::new(folder.path()).brains(),
            Err(KnowledgeError::Malformed { .. })
        ));
    }

    #[test]
    fn retrieval_is_capped_at_k() {
        let source = StaticSource::new().with_snippets(vec![
            snippet("one"),
            snippet("two"),
            snippet("three"),
        ]);
        assert_eq!(source.retrieve("anything", 2).unwrap().len(), 2);
        assert_eq!(source.retrieve("anything", 0).unwrap().len(), 0);
    }

    #[test]
    fn a_folder_without_snippets_retrieves_nothing_rather_than_failing() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(
            JsonSource::new(folder.path())
                .retrieve("anything", 3)
                .unwrap(),
            Vec::new()
        );
    }

    #[test]
    fn the_prompt_file_is_named_after_the_state() {
        assert_eq!(prompt_file(RunState::Plan), "prompts/plan.json");
        assert_eq!(prompt_file(RunState::Execute), "prompts/execute.json");
        assert_eq!(prompt_file(RunState::Tune), "prompts/tune.json");
    }
}
