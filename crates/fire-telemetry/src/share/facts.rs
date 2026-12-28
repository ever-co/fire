// SPDX-License-Identifier: Apache-2.0
//! What a shared row is checked against: the knowledge-base release (spec F18, D-F18-11,
//! D-F18-12 step 3, D-F18-17 step 2).
//!
//! Fire checks a record against the release it holds; the ingest checks an envelope against the
//! release it names. Both ask the same four questions, so both read one trait, and the one
//! implementation over a verified [`Release`] is here.

use fire_kb::Release;
use fire_types::kb::{PriorCoefficient, RowHub};
use fire_types::telemetry::ShareKb;
use serde_json::Value;

/// What a release declares of one engine parameter (`AR-F03-41`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Declared {
    /// A number.
    Number,
    /// A boolean.
    Bool,
    /// One of these values.
    Values(Vec<String>),
}

/// The questions a row is checked with.
pub trait ReleaseFacts {
    /// The release itself.
    fn kb(&self) -> ShareKb;
    /// The SHA-256 of the artifact pinned as `artifact`. `None`: no such pin.
    fn artifact_sha256(&self, artifact: &str) -> Option<String>;
    /// The SHA-256 the release's tier of model candidates states for the file `hub` names: its
    /// repository at its commit, and the path of one build in it (spec F18, D-F18-54). `None`:
    /// the tier names no such build. The default knows none.
    fn hub_sha256(&self, hub: &RowHub) -> Option<String> {
        let _ = hub;
        None
    }
    /// The build of `engine` the release pins. `None`: the release has no such engine.
    fn engine_build(&self, engine: &str) -> Option<String>;
    /// What the release declares of the parameter `name` of `engine`. `None`: it declares none
    /// of that name.
    fn declared(&self, engine: &str, name: &str) -> Option<Declared>;
    /// The coefficient the release's prior table row `id` states (D-F18-46). `None`: the table
    /// has no row of that id.
    fn prior(&self, id: &str) -> Option<PriorCoefficient>;
}

impl ReleaseFacts for Release {
    fn kb(&self) -> ShareKb {
        ShareKb {
            channel: self.manifest().channel,
            release: self.release(),
        }
    }

    fn artifact_sha256(&self, artifact: &str) -> Option<String> {
        // The pins the release signed, and no pin of a model nobody has run that a person
        // named: a row of one is not shared (spec F18, D-F18-54).
        self.signed_artifact(artifact)
            .map(|entry| entry.pin.sha256.clone())
    }

    fn hub_sha256(&self, hub: &RowHub) -> Option<String> {
        // The lines a person took, each read from an archive the signed manifest names by its
        // digest: what the tier states of the file, never what an address served.
        self.taken()
            .iter()
            .filter(|held| held.line.repo == hub.repo && held.line.revision == hub.revision)
            .flat_map(|held| held.line.builds.iter())
            .find(|build| build.file == hub.file)
            .map(|build| build.sha256.as_str().to_owned())
    }

    fn engine_build(&self, engine: &str) -> Option<String> {
        self.article(engine)?
            .meta
            .field("pin")?
            .get("build")?
            .as_str()
            .map(str::to_owned)
    }

    fn declared(&self, engine: &str, name: &str) -> Option<Declared> {
        // The parameters the engine's recipes declare: a recipe's `subject` is the engine it
        // is of, and its `params` are what its steps may be given.
        self.recipes().iter().find_map(|entry| {
            if entry.recipe.get("subject").and_then(Value::as_str) != Some(engine) {
                return None;
            }
            declared_param(entry.recipe.get("params")?.get(name)?)
        })
    }

    fn prior(&self, id: &str) -> Option<PriorCoefficient> {
        self.results()
            .priors
            .iter()
            .find(|prior| prior.id == id)
            .map(|prior| prior.coefficient)
    }
}

/// A recipe parameter's declaration, in the recipe schema's words (`type`: `enum`, `int`,
/// `bool`; a `ref` is never a flag's value).
pub fn declared_param(param: &Value) -> Option<Declared> {
    match param.get("type")?.as_str()? {
        "int" => Some(Declared::Number),
        "bool" => Some(Declared::Bool),
        "enum" => Some(Declared::Values(
            param
                .get("values")?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        )),
        _ => None,
    }
}

/// A release with its tier of model candidates, as the stats ingest holds one (spec F18,
/// D-F18-17 step 2, D-F18-54): a row that names a candidate's file on the hub is checked against
/// the tier's own line, whoever took it on whichever machine. Every other question is the
/// release's.
pub struct WithTier {
    /// The release.
    pub release: std::sync::Arc<Release>,
    /// Its tier, when the state root has fetched it. `None`: no row of a candidate is accepted.
    pub tier: Option<fire_kb::candidates::Tier>,
}

impl ReleaseFacts for WithTier {
    fn kb(&self) -> ShareKb {
        ReleaseFacts::kb(self.release.as_ref())
    }

    fn artifact_sha256(&self, artifact: &str) -> Option<String> {
        ReleaseFacts::artifact_sha256(self.release.as_ref(), artifact)
    }

    fn hub_sha256(&self, hub: &RowHub) -> Option<String> {
        let line = self.tier.as_ref()?.find(&hub.repo).ok()??;
        // The tier finds a repository whatever its letter case; a row names it as the tier does.
        if line.repo != hub.repo || line.revision != hub.revision {
            return None;
        }
        line.builds
            .iter()
            .find(|build| build.file == hub.file)
            .map(|build| build.sha256.as_str().to_owned())
    }

    fn engine_build(&self, engine: &str) -> Option<String> {
        ReleaseFacts::engine_build(self.release.as_ref(), engine)
    }

    fn declared(&self, engine: &str, name: &str) -> Option<Declared> {
        ReleaseFacts::declared(self.release.as_ref(), engine, name)
    }

    fn prior(&self, id: &str) -> Option<PriorCoefficient> {
        ReleaseFacts::prior(self.release.as_ref(), id)
    }
}

/// A fake release for tests: what it pins and declares is set by hand.
#[derive(Debug, Clone, Default)]
pub struct FixedFacts {
    /// The release.
    pub kb: Option<ShareKb>,
    /// Pinned artifacts and their digests.
    pub artifacts: Vec<(String, String)>,
    /// Builds of the tier, each as a row names it on the hub, and their digests.
    pub hubs: Vec<(RowHub, String)>,
    /// Engines and their pinned builds.
    pub engines: Vec<(String, String)>,
    /// Declared parameters: engine, name, what it is.
    pub params: Vec<(String, String, Declared)>,
    /// The prior table's rows: id, coefficient.
    pub priors: Vec<(String, PriorCoefficient)>,
}

impl ReleaseFacts for FixedFacts {
    fn kb(&self) -> ShareKb {
        self.kb.unwrap_or(ShareKb {
            channel: fire_types::Channel::Edge,
            release: 1,
        })
    }

    fn artifact_sha256(&self, artifact: &str) -> Option<String> {
        self.artifacts
            .iter()
            .find(|(id, _)| id == artifact)
            .map(|(_, sha)| sha.clone())
    }

    fn hub_sha256(&self, hub: &RowHub) -> Option<String> {
        self.hubs
            .iter()
            .find(|(of, _)| {
                of.repo == hub.repo && of.revision == hub.revision && of.file == hub.file
            })
            .map(|(_, sha)| sha.clone())
    }

    fn engine_build(&self, engine: &str) -> Option<String> {
        self.engines
            .iter()
            .find(|(id, _)| id == engine)
            .map(|(_, build)| build.clone())
    }

    fn declared(&self, engine: &str, name: &str) -> Option<Declared> {
        self.params
            .iter()
            .find(|(of, param, _)| of == engine && param == name)
            .map(|(_, _, declared)| declared.clone())
    }

    fn prior(&self, id: &str) -> Option<PriorCoefficient> {
        self.priors
            .iter()
            .find(|(of, _)| of == id)
            .map(|(_, coefficient)| *coefficient)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_recipe_parameter_is_declared_by_its_type() {
        assert_eq!(
            declared_param(&json!({ "type": "int", "from": "plan" })),
            Some(Declared::Number)
        );
        assert_eq!(
            declared_param(&json!({ "type": "enum", "values": ["on", "off"] })),
            Some(Declared::Values(vec!["on".to_owned(), "off".to_owned()]))
        );
        assert_eq!(
            declared_param(&json!({ "type": "ref", "ref": "fire_path" })),
            None
        );
    }
}
