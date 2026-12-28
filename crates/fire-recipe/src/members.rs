// SPDX-License-Identifier: Apache-2.0
//! The members this build reads and does not carry out yet (spec F01, D-F01-57).
//!
//! The knowledge base's schema states a shape before a type reads it, and a type reads it before
//! the executor carries it out (D-F01-56). Between the last two, a recipe that states the member
//! must not be carried out as if it did not: an unpack that ignored `over` would leave the wrong
//! files, a server started without its prefix would listen nowhere. So each member has a name
//! here, a build lists the ones it does not carry out ([`crate::Capabilities::not_built`]), and
//! selection passes over a variant that states one of them, with `STEP_KIND_NOT_BUILT` and a
//! sentence naming the member — exactly as for a step kind that is not built.
//!
//! The pull request that builds a member takes it off the build's list; when the list is empty,
//! this module is what says so.

use fire_kb::Release;
use fire_types::recipe::{
    ArgvItem, Env, EnvValue, ParamRef, Recipe, RecipeStep, RecipeVariant, RefKind,
};
use fire_types::service::{ServiceExec, ServiceRef};

use crate::class::{definition, every_step};

/// One member of a recipe, of a service definition or of a runtime article that the first batch
/// of shapes added (spec F01 §7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Member {
    /// `over` on an `unpack` step (spec F04, D-F04-170).
    UnpackOver,
    /// `drop_top_folder` on an `unpack` step (D-F04-171).
    DropTopFolder,
    /// A literal followed by one reference, as one argument or environment value (D-F04-172).
    Prefixed,
    /// A parameter of `ref: model_folder` that the variant uses (D-F04-175).
    ModelFolder,
    /// `interpreter` on a `py_env` step (D-F04-174).
    Interpreter,
    /// `py_env.program` on the runtime article of a `py_env` step's tool (D-F04-173).
    ToolProgram,
    /// `keep_as` on a `run` step (D-F04-176).
    KeepAs,
    /// `{state_dir}` in a service definition (spec F10, D-F10-122).
    StateDir,
    /// `exec.container.shm_mib` in a service definition (D-F10-124).
    SharedMemory,
}

impl Member {
    /// Every member, in the order of spec F01 §7.2.
    pub const ALL: [Self; 9] = [
        Self::UnpackOver,
        Self::DropTopFolder,
        Self::Prefixed,
        Self::ModelFolder,
        Self::Interpreter,
        Self::ToolProgram,
        Self::KeepAs,
        Self::StateDir,
        Self::SharedMemory,
    ];

    /// What a recipe writes to state the member, for the sentence a person reads.
    pub const fn written(self) -> &'static str {
        match self {
            Self::UnpackOver => "`over` on an `unpack` step",
            Self::DropTopFolder => "`drop_top_folder` on an `unpack` step",
            Self::Prefixed => "a value written as a prefix and a reference",
            Self::ModelFolder => "a parameter of `ref: model_folder`",
            Self::Interpreter => "`interpreter` on a `py_env` step",
            Self::ToolProgram => "`py_env.program` on its tool's runtime article",
            Self::KeepAs => "`keep_as` on a `run` step",
            Self::StateDir => "`{state_dir}` in a service definition",
            Self::SharedMemory => "`shm_mib` on a service definition's container",
        }
    }
}

/// One member a variant states, and the step that states it. `None`: the variant as a whole.
pub(crate) type Stated = (Member, Option<String>);

/// Every member of [`Member::ALL`] that `variant` states, in its steps, in the service
/// definitions its steps name and in the parameters it uses, in the order they are met.
///
/// A definition that cannot be read states nothing here: selection refuses its step for that
/// reason already (`RECIPE_INVALID`), and saying a second thing about it would hide the first.
pub(crate) fn stated(recipe: &Recipe, variant: &RecipeVariant, release: &Release) -> Vec<Stated> {
    let mut found = Vec::new();
    for step in every_step(variant) {
        let mut add = |member: Member| found.push((member, Some(step.id().to_owned())));
        match step {
            RecipeStep::Unpack(unpack) => {
                if !unpack.over.is_empty() {
                    add(Member::UnpackOver);
                }
                if unpack.drop_top_folder.is_some() {
                    add(Member::DropTopFolder);
                }
            }
            RecipeStep::PyEnv(py_env) => {
                if py_env.interpreter.is_some() || py_env.interpreter_bin.is_some() {
                    add(Member::Interpreter);
                }
                if crate::pyenv::names_a_program(release, &py_env.tool) {
                    add(Member::ToolProgram);
                }
            }
            RecipeStep::Run(run) => {
                if run.keep_as.is_some() {
                    add(Member::KeepAs);
                }
                if prefixed(&run.args, &run.env) {
                    add(Member::Prefixed);
                }
            }
            RecipeStep::Container(container) => {
                if prefixed(&container.run.args, &container.run.env) {
                    add(Member::Prefixed);
                }
            }
            RecipeStep::Installer(installer) => {
                if prefixed(&installer.args, &Env::new()) {
                    add(Member::Prefixed);
                }
            }
            RecipeStep::Service(service) => {
                let Ok(definition) = definition(release, &recipe.subject, &service.service) else {
                    continue;
                };
                let Some(exec) = &definition.exec else {
                    continue;
                };
                if prefixed(&exec.args, &exec.env) {
                    add(Member::Prefixed);
                }
                if names(exec, ServiceRef::StateDir) {
                    add(Member::StateDir);
                }
                if exec
                    .container
                    .as_ref()
                    .is_some_and(|container| container.shm_mib.is_some())
                {
                    add(Member::SharedMemory);
                }
            }
            _ => {}
        }
    }
    // A parameter is the variant's only where the variant uses it (D-F04-154); where that
    // cannot be told, every parameter counts.
    let used = crate::params::used_by(recipe, variant, release);
    let folder = recipe.params.iter().any(|(name, param)| {
        param.reference == Some(RefKind::ModelFolder)
            && used.as_ref().is_none_or(|used| used.names(name))
    });
    if folder {
        found.push((Member::ModelFolder, None));
    }
    found
}

/// Whether an argument array or an environment holds a prefixed value.
fn prefixed(args: &[ArgvItem], env: &Env) -> bool {
    args.iter()
        .any(|item| matches!(item, ArgvItem::Prefixed(_)))
        || env
            .values()
            .any(|value| matches!(value, EnvValue::Prefixed(_)))
}

/// Whether a definition's `exec` names one of its own references, whole or after a prefix.
pub(crate) fn names(exec: &ServiceExec, own: ServiceRef) -> bool {
    let is = |reference: &ParamRef| ServiceRef::of(reference) == Some(own);
    exec.args.iter().any(|item| match item {
        ArgvItem::Value(value) => crate::params::reference_of(value).is_some_and(is),
        ArgvItem::If(conditional) => crate::params::reference_of(&conditional.then).is_some_and(is),
        ArgvItem::Prefixed(prefixed) => is(&prefixed.reference),
    }) || exec
        .env
        .values()
        .any(|value| value.reference().is_some_and(is))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_member_has_a_sentence_of_its_own() {
        let mut written: Vec<&str> = Member::ALL.iter().map(|member| member.written()).collect();
        written.sort_unstable();
        written.dedup();
        assert_eq!(written.len(), Member::ALL.len());
    }
}
