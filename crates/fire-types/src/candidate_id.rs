// SPDX-License-Identifier: Apache-2.0
//! The id of a candidate (spec F09, D-F09-41).

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Candidate, KbRef};

/// What names one candidate of a ranking: `<engine id>/<artifact id>`.
///
/// A ranking holds one candidate per model file per engine, and both parts are the knowledge
/// base's own ids. So the id names exactly one candidate of a slot, is the same on every run
/// over one release, and stays the same across releases for as long as both ids do. It is what a
/// brain's answer names, what a journal line and an event carry, and what a view sends back to
/// pick one.
///
/// It is never absent: a candidate always has an engine and an artifact. It is not a
/// knowledge-base id itself and nothing is looked up by it in a release; the two parts are.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct CandidateId(String);

impl CandidateId {
    /// The id of the candidate that runs `artifact` on `engine`.
    pub fn of(engine: &KbRef, artifact: &KbRef) -> Self {
        Self(format!("{engine}/{artifact}"))
    }

    /// The id as it is written.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The id as an owned string, for the documents that carry it as one.
    pub fn into_string(self) -> String {
        self.0
    }
}

impl fmt::Display for CandidateId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Candidate {
    /// This candidate's id.
    pub fn id(&self) -> CandidateId {
        CandidateId::of(&self.engine, &self.artifact)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_is_the_engine_and_the_artifact() {
        let id = CandidateId::of(&KbRef::from("engine.a"), &KbRef::from("file.b"));
        assert_eq!(id.as_str(), "engine.a/file.b");
        assert_eq!(id.to_string(), "engine.a/file.b");
        assert_eq!(
            serde_json::to_string(&id).ok().as_deref(),
            Some("\"engine.a/file.b\"")
        );
    }
}
