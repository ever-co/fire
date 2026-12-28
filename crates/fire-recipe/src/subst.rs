// SPDX-License-Identifier: Apache-2.0
//! Substitution into arguments, environment values and paths (spec F04, D-F04-13).
//!
//! Two promises are kept here and nowhere else. **A substitution cannot add an argument:** one
//! element of a recipe's array becomes one element of the resolved array — or none, for a
//! conditional element whose condition is false — whatever the value holds. **A path cannot
//! leave its root:** after substitution it is checked by one function, [`path_refusal`], on
//! every operating system, so a recipe means the same thing everywhere.

use std::collections::BTreeMap;

use fire_kb::Release;
use fire_types::action::{Binding, ParamValue};
use fire_types::recipe::{
    ArgvItem, BuiltinRef, Env, EnvValue, FirePath, PathPart, Prefixed, Recipe, RefKind, Value,
};
use fire_types::service::{JoinedValue, ResolvedValue, ServiceRef};
use fire_types::{ActionCode, KbRef};

use crate::finding::Finding;

/// The folders under the state root a recipe's path may begin with.
const ROOTS: [&str; 3] = ["engines", "envs", "models"];

/// Names some supported system keeps for devices, whatever stands after a dot.
const DEVICES: [&str; 4] = ["con", "prn", "aux", "nul"];

/// The same, for the names that end in one digit.
const NUMBERED_DEVICES: [&str; 2] = ["com", "lpt"];

/// Why `path` is not a path under Fire's roots, or `None` when it is one.
///
/// The rules are those of D-F04-13, and they are the same on every system: relative, with
/// forward slashes; no empty component, no `.` and no `..`; only letters, digits, space, dot,
/// underscore and dash — so no drive, no colon and no back slash; no component that ends in a
/// dot or a space; no component a system reserves for a device; the first component is one
/// of `engines`, `envs` or `models`; and there is a second one, because what a recipe makes is
/// under a root and is never the root.
pub(crate) fn path_refusal(path: &str) -> Option<String> {
    if path.is_empty() {
        return Some("it is empty".to_owned());
    }
    for (position, component) in path.split('/').enumerate() {
        if component.is_empty() {
            return Some("it is absolute or has an empty component".to_owned());
        }
        if component == "." || component == ".." {
            return Some(format!("it holds `{component}`"));
        }
        if let Some(found) = component
            .chars()
            .find(|found| !(found.is_ascii_alphanumeric() || " ._-".contains(*found)))
        {
            return Some(format!(
                "it holds the character `{}`",
                found.escape_default()
            ));
        }
        if component.ends_with(['.', ' ']) {
            return Some(format!("`{component}` ends in a dot or a space"));
        }
        if is_device(component) {
            return Some(format!(
                "`{component}` is a name a system keeps for a device"
            ));
        }
        if position == 0 && !ROOTS.contains(&component) {
            return Some(format!(
                "it begins with `{component}`, which is not one of Fire's roots"
            ));
        }
    }
    if !path.contains('/') {
        return Some("it is one of Fire's roots itself, and not something under one".to_owned());
    }
    None
}

pub(crate) fn is_device(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches(' ')
        .to_ascii_lowercase();
    DEVICES.contains(&stem.as_str())
        || NUMBERED_DEVICES.iter().any(|device| {
            stem.strip_prefix(device)
                .is_some_and(|rest| rest.len() == 1 && rest.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// What the subject article's own pin states: the two built-in references (D-F04-14).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PinFields {
    build: Option<String>,
    version: Option<String>,
}

impl PinFields {
    /// The pin of `subject`'s article, as the release states it. A field the article does not
    /// state is absent, and a recipe that uses it is refused.
    pub(crate) fn of(release: &Release, subject: &KbRef) -> Self {
        let pin = release
            .article(subject.as_str())
            .and_then(|article| article.meta.field("pin"));
        let field = |name: &str| {
            pin.and_then(|pin| pin.get(name))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        };
        Self {
            build: field("build"),
            version: field("version"),
        }
    }

    pub(crate) fn get(&self, reference: BuiltinRef) -> Option<&str> {
        match reference {
            BuiltinRef::PinBuild => self.build.as_deref(),
            BuiltinRef::PinVersion => self.version.as_deref(),
        }
    }
}

/// Where an argument array or an environment stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// The `exec` of a service definition: the service's own references are filled in at start.
    Service,
    /// A `run` step: nothing in it waits for a start.
    Run,
}

/// How a kept folder's path writes a model (D-F04-176): a pin's digest, by its id, and the
/// components written so, to check each stands whole.
type ModelDigests<'f> = (&'f dyn Fn(&KbRef) -> Option<String>, &'f mut Vec<String>);

/// The resolved parameters of one recipe, and what a reference to each becomes.
pub(crate) struct Scope<'a> {
    pub(crate) recipe: &'a Recipe,
    pub(crate) bindings: &'a [Binding],
    pub(crate) pin: PinFields,
}

impl Scope<'_> {
    /// Why a reference has no value: a part of the model the planned model does not have (the
    /// knowledge base's R-K07-11), or a name that is no parameter of the recipe.
    fn unbound(&self, name: &str, field: &str) -> Finding {
        match self.recipe.params.get(name) {
            Some(param) if param.reference == Some(RefKind::ModelPart) => Finding::new(
                ActionCode::ParamUnresolved,
                field,
                format!(
                    "`{{{name}}}` reads the model's part `{}`, which the planned model does not \
                     have",
                    param.part.as_deref().unwrap_or_default()
                ),
            ),
            _ => Finding::invalid(
                field,
                format!("`{{{name}}}` names no parameter of the recipe"),
            ),
        }
    }

    /// The value of a declared parameter.
    pub(crate) fn value(&self, name: &str) -> Option<&ParamValue> {
        self.bindings
            .iter()
            .find(|binding| binding.name == name)
            .map(|binding| &binding.value)
    }

    /// A path with every reference filled in: relative to the state root, with forward
    /// slashes, and accepted by [`path_refusal`].
    pub(crate) fn path(&self, path: &FirePath, field: &str) -> Result<String, Finding> {
        self.path_with(path, field, None)
    }

    /// The folder a `run` step keeps (D-F04-176): a path like any other, under `models/`, in
    /// which a `ref: model` parameter stands as one whole component, written as the first
    /// sixteen characters of its pin's SHA-256 (`digest_of` answers a pin's), so that two
    /// builds of one model never meet in one folder.
    pub(crate) fn kept(
        &self,
        path: &FirePath,
        field: &str,
        digest_of: &dyn Fn(&KbRef) -> Option<String>,
    ) -> Result<String, Finding> {
        let refused = |why: String| Finding::new(ActionCode::PathRefused, field, why);
        // Every model stands as one whole component, wherever it is written, read from the path
        // as written and not from what it became.
        let is_model = |name: &str| {
            self.recipe
                .params
                .get(name)
                .is_some_and(|param| param.reference == Some(RefKind::Model))
        };
        if let Some(name) = crate::check::model_not_whole(path, &is_model) {
            return Err(refused(format!(
                "`{}` writes the model `{{{name}}}` as part of a component, and it stands as one \
                 whole",
                path.as_str()
            )));
        }
        let mut models: Vec<String> = Vec::new();
        let text = self.path_with(path, field, Some((digest_of, &mut models)))?;
        if !text.starts_with(crate::check::KEPT_ROOT) {
            return Err(refused(format!(
                "`{}` is `{text}`, and a folder a step keeps lies under `{}`",
                path.as_str(),
                crate::check::KEPT_ROOT
            )));
        }
        Ok(text)
    }

    fn path_with(
        &self,
        path: &FirePath,
        field: &str,
        mut model: Option<ModelDigests<'_>>,
    ) -> Result<String, Finding> {
        let mut text = String::new();
        for part in path.parts() {
            match part {
                PathPart::Text(piece) => text.push_str(piece),
                PathPart::Builtin(reference) => {
                    let Some(value) = self.pin.get(reference) else {
                        return Err(Finding::invalid(
                            field,
                            format!(
                                "`{}` is used and the pin of `{}` does not state it",
                                reference.as_str(),
                                self.recipe.subject
                            ),
                        ));
                    };
                    text.push_str(value);
                }
                PathPart::Param(name) => match self.value(name) {
                    Some(ParamValue::FirePath(value) | ParamValue::Enum(value)) => {
                        text.push_str(value);
                    }
                    Some(ParamValue::Int(value)) => text.push_str(&value.to_string()),
                    Some(ParamValue::ModelFile(pin))
                        if model.is_some()
                            && self
                                .recipe
                                .params
                                .get(name)
                                .and_then(|param| param.reference)
                                == Some(RefKind::Model) =>
                    {
                        let Some((digest_of, models)) = model.as_mut() else {
                            continue;
                        };
                        // As many characters of the digest as the stand-in `check` holds the
                        // path to has.
                        let width = crate::check::KEPT_MODEL_STAND_IN.len();
                        let Some(digest) = digest_of(pin).filter(|digest| digest.len() >= width)
                        else {
                            return Err(Finding::new(
                                ActionCode::ParamUnresolved,
                                field,
                                format!("`{pin}` is not a pin of the release"),
                            ));
                        };
                        text.push_str(&digest[..width]);
                        models.push(digest[..width].to_owned());
                    }
                    Some(_) => {
                        return Err(Finding::new(
                            ActionCode::PathRefused,
                            field,
                            format!("the parameter `{name}` is not of a kind a path may hold"),
                        ));
                    }
                    None => return Err(self.unbound(name, field)),
                },
            }
        }
        match path_refusal(&text) {
            None => Ok(text),
            Some(why) => Err(Finding::new(
                ActionCode::PathRefused,
                field,
                format!("`{}` is refused: {why}", path.as_str()),
            )),
        }
    }

    /// One whole value: text as it is written, or what one reference stands for.
    ///
    /// `secret` says whether the per-start secret may stand here: it may be an environment
    /// value and never an argument, which another user of the machine can read.
    fn element(
        &self,
        value: &Value,
        place: Place,
        secret: bool,
        field: &str,
    ) -> Result<ResolvedValue, Finding> {
        let reference = match value {
            Value::Literal(literal) => return Ok(ResolvedValue::Text(literal.as_str().to_owned())),
            Value::Ref(reference) => reference,
        };
        let name = reference.name();
        if place == Place::Service
            && let Some(late) = ServiceRef::of(reference)
        {
            if late == ServiceRef::UpstreamKey && !secret {
                return Err(Finding::invalid(
                    field,
                    "the per-start secret is never an argument",
                ));
            }
            return Ok(ResolvedValue::Late { late });
        }
        let refused = |what: &str| {
            Err(Finding::invalid(
                field,
                format!("the parameter `{name}` is {what}, which may not stand here"),
            ))
        };
        match self.value(name) {
            None => Err(self.unbound(name, field)),
            Some(ParamValue::Enum(text)) => Ok(ResolvedValue::Text(text.clone())),
            Some(ParamValue::Int(number)) => Ok(ResolvedValue::Text(number.to_string())),
            Some(ParamValue::ModelId(id)) => Ok(ResolvedValue::Text(id.as_str().to_owned())),
            Some(ParamValue::FirePath(path)) => Ok(ResolvedValue::Path { path: path.clone() }),
            Some(ParamValue::ModelFile(pin)) => Ok(ResolvedValue::Stored {
                stored: pin.clone(),
            }),
            // The folder of the model's build, by the build's main pin (D-F04-175): the store
            // says where it is once it is laid out, as it does for a stored file.
            Some(ParamValue::ModelFolder(pin)) => Ok(ResolvedValue::StoredFolder {
                stored_folder: pin.clone(),
            }),
            Some(ParamValue::Port) if place == Place::Service => Ok(ResolvedValue::Late {
                late: ServiceRef::Port,
            }),
            Some(ParamValue::Port) => refused("a port, which only a service's start has"),
            Some(ParamValue::Bool(_)) => refused("a `bool`, which is only ever a condition"),
            Some(ParamValue::Artifact(_)) => refused("an artifact"),
            Some(ParamValue::Service(_)) => refused("a service instance"),
        }
    }

    /// A literal followed by one reference, as one value (D-F04-172). A prefixed text is text,
    /// joined here. A prefixed path, stored file or value of a start keeps its two parts, and
    /// is joined when the program is started: the action never holds this machine's path.
    fn prefixed(
        &self,
        prefixed: &Prefixed,
        place: Place,
        field: &str,
    ) -> Result<ResolvedValue, Finding> {
        if place == Place::Service
            && ServiceRef::of(&prefixed.reference) == Some(ServiceRef::UpstreamKey)
        {
            return Err(Finding::invalid(
                field,
                "the per-start secret is one whole environment value, never the end of a \
                 prefixed one",
            ));
        }
        let prefix = prefixed.prefix.as_str();
        let reference = Value::Ref(prefixed.reference.clone());
        let then = match self.element(&reference, place, false, &format!("{field}.ref"))? {
            ResolvedValue::Text(text) => return Ok(ResolvedValue::Text(format!("{prefix}{text}"))),
            ResolvedValue::Late { late } => JoinedValue::Late { late },
            ResolvedValue::Path { path } => JoinedValue::Path { path },
            ResolvedValue::Stored { stored } => JoinedValue::Stored { stored },
            ResolvedValue::StoredFolder { stored_folder } => {
                JoinedValue::StoredFolder { stored_folder }
            }
            // One reference never resolves to a prefixed value: only this function makes one.
            ResolvedValue::Prefixed { .. } => {
                return Err(Finding::invalid(field, "a prefix within a prefixed value"));
            }
        };
        Ok(ResolvedValue::Prefixed {
            prefix: prefix.to_owned(),
            then,
        })
    }

    /// An argument array. Each element of the recipe gives exactly one element, except a
    /// conditional one, which gives its literal or nothing.
    pub(crate) fn argv(
        &self,
        items: &[ArgvItem],
        place: Place,
        field: &str,
    ) -> Result<Vec<ResolvedValue>, Finding> {
        let mut out = Vec::with_capacity(items.len());
        for (position, item) in items.iter().enumerate() {
            let here = format!("{field}.{position}");
            match item {
                ArgvItem::Value(value) => out.push(self.element(value, place, false, &here)?),
                ArgvItem::Prefixed(prefixed) => out.push(self.prefixed(prefixed, place, &here)?),
                ArgvItem::If(conditional) => match self.value(&conditional.condition) {
                    Some(ParamValue::Bool(true)) => {
                        // A literal, or one parameter's value, added whole (D-F04-105).
                        out.push(self.element(
                            &conditional.then,
                            place,
                            false,
                            &format!("{here}.then"),
                        )?);
                    }
                    Some(ParamValue::Bool(false)) => {}
                    _ => {
                        return Err(Finding::invalid(
                            here,
                            format!(
                                "the condition `{}` is not a `bool` parameter of the recipe",
                                conditional.condition
                            ),
                        ));
                    }
                },
            }
        }
        Ok(out)
    }

    /// Environment values by name.
    pub(crate) fn env(
        &self,
        env: &Env,
        place: Place,
        field: &str,
    ) -> Result<BTreeMap<String, ResolvedValue>, Finding> {
        env.iter()
            .map(|(name, value)| {
                let here = format!("{field}.{name}");
                match value {
                    EnvValue::Value(value) => self.element(value, place, true, &here),
                    EnvValue::Prefixed(prefixed) => self.prefixed(prefixed, place, &here),
                }
                .map(|resolved| (name.clone(), resolved))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_cannot_leave_its_root() {
        for accepted in [
            "engines/example/b1",
            "engines/example/b1/bin/tool.exe",
            "models/a..b/c",
            "envs/v1.2/x y",
        ] {
            assert_eq!(path_refusal(accepted), None, "{accepted}");
        }
        // A root alone is never what a recipe names: only something under one.
        for refused in ROOTS {
            assert!(path_refusal(refused).is_some(), "{refused:?} was accepted");
        }
        for refused in [
            "",
            "/engines/x",
            "engines//x",
            "engines/x/",
            "../x",
            "engines/../x",
            "engines/..",
            "engines/./x",
            "runs/x",
            "kb/x",
            "Engines/x",
            "C:/x",
            "engines/C:/x",
            "engines\\x",
            "engines/x\\..\\y",
            "engines/x?",
            "engines/x*",
            "engines/\"x\"",
            "engines/x\ny",
            "engines/~",
        ] {
            assert!(path_refusal(refused).is_some(), "{refused:?} was accepted");
        }
    }

    #[test]
    fn reserved_names_are_refused_on_every_system() {
        // No `cfg` stands between these and any target: a recipe means one thing everywhere.
        for refused in [
            "engines/con",
            "engines/CON",
            "engines/nul.txt",
            "engines/Aux.tar.gz",
            "engines/prn /x",
            "engines/com1",
            "engines/LPT9.log",
            "engines/x.",
            "engines/x ",
            "engines/x./y",
            "engines/x:stream",
        ] {
            assert!(path_refusal(refused).is_some(), "{refused:?} was accepted");
        }
        // A name that merely begins like one is a name.
        for accepted in [
            "engines/console",
            "engines/com",
            "engines/com10",
            "engines/nullable",
        ] {
            assert_eq!(path_refusal(accepted), None, "{accepted}");
        }
    }
}
