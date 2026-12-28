// SPDX-License-Identifier: Apache-2.0
//! Where a parameter's value comes from (spec F04, D-F04-10 … D-F04-12, D-F04-14, D-F04-15).
//!
//! No parameter is free text, and **Fire maps no name to a meaning**: a parameter called
//! `threads` is not a number of cores because of its name. The recipe says which fact it
//! reads; a `ref` kind has the one meaning its kind has; an answer comes from the brain or the
//! user, else the recipe's default. A parameter with no value is [`Unresolved`], said out
//! loud, and the action list is not built: nothing is ever resolved to nought, to an empty
//! string or to "whatever the program defaults to".

use std::collections::{BTreeMap, BTreeSet};

use fire_kb::{FactValue, Facts, Release};
use fire_types::action::{Binding, Origin, ParamValue, Unresolved, UnresolvedWhy};
use fire_types::kb::{ArticleType, FactPath};
use fire_types::recipe::{
    ArgvItem, FirePath, ParamDefault, ParamSource, ParamType, PathPart, Recipe, RecipeParam,
    RecipeStep, RecipeVariant, RefKind, Value, Verb,
};
use fire_types::service::{MemoryClaim, ServiceRef};
use fire_types::{ActionCode, KbRef, ServiceId};

use fire_types::ServeFacts;

use crate::class::definition;
use crate::finding::Finding;
use crate::subst::{PinFields, path_refusal};

/// The model a recipe is run for: the slot's, for an engine; the brain's own, for its sidecar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSource {
    /// The model's id as the plan names it, `model.<slug>`.
    pub id: KbRef,
    /// The model file, by its pin's id.
    pub artifact: KbRef,
    /// The other files the model is loaded from, by their role (`mmproj`, `vae`): each part's
    /// pin (the knowledge base's R-K07-4). Empty: the model is its one file.
    pub parts: BTreeMap<String, KbRef>,
    /// Whether the model's build states a folder (spec F05, D-F05-34): then a `ref:
    /// model_folder` parameter is the folder the store lays out of it (D-F04-175). `false` is
    /// stated: the build is one file, and has no folder to hand over.
    pub folder: bool,
}

/// What parameters are read from.
///
/// Nothing here is a default. A member that is absent is a source that has nothing to give,
/// and a parameter that needs it is unresolved.
pub struct Sources<'a> {
    /// The facts: the machine profile, the plan and what is installed, read as one.
    pub facts: &'a dyn Facts,
    /// The slot the recipe is run for. Absent: it is run for none, and a step that names a
    /// service is then refused.
    pub slot: Option<&'a str>,
    /// The model the recipe is run for. Absent: it is run for none.
    pub model: Option<ModelSource>,
    /// The service instance registered for the slot. Absent: none is registered yet.
    pub service: Option<ServiceId>,
    /// The brain's answers by parameter name, as F09 validated them. A parameter with no entry
    /// was not answered.
    pub brain: BTreeMap<String, ParamValue>,
    /// The user's constraints and answers by parameter name. A parameter with no entry was not
    /// answered.
    pub user: BTreeMap<String, ParamValue>,
    /// What the plan's memory rests on, and so what its engine must be started with
    /// (D-F04-15): F06's `ServeFacts`, as the memory plan states them. Absent: no plan was
    /// computed for what the recipe is run for.
    pub serve: Option<ServeFacts>,
    /// What the plan says the slot's instance will hold. Absent: the plan stated no memory;
    /// nothing is then checked before a start, and it is never read as a claim of nought.
    pub claim: Option<MemoryClaim>,
    /// Values a declared `retry` gave parameters of this recipe, by name (D-F04-29). Each
    /// stands before every other source and is bound with [`Origin::Retry`]. Empty: no retry
    /// changed anything.
    pub retried: BTreeMap<String, ParamValue>,
}

impl<'a> Sources<'a> {
    /// Sources that hold the facts and nothing else.
    pub fn of(facts: &'a dyn Facts) -> Self {
        Self {
            facts,
            slot: None,
            model: None,
            service: None,
            brain: BTreeMap::new(),
            user: BTreeMap::new(),
            serve: None,
            claim: None,
            retried: BTreeMap::new(),
        }
    }
}

/// Why no action list is built.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Refused {
    /// The parameters that have no value, each with why (D-F04-12).
    pub unresolved: Vec<Unresolved>,
    /// Every other refusal, each with its field and its code.
    pub findings: Vec<Finding>,
}

impl Refused {
    /// The code a plan shows for the refusal: `PARAM_UNRESOLVED` when a parameter has no
    /// value, else the code of the first finding.
    pub fn code(&self) -> ActionCode {
        if self.unresolved.is_empty() {
            self.findings
                .first()
                .map_or(ActionCode::RecipeInvalid, |finding| finding.code)
        } else {
            ActionCode::ParamUnresolved
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.unresolved.is_empty() && self.findings.is_empty()
    }

    pub(crate) fn of(finding: Finding) -> Self {
        Self {
            unresolved: Vec::new(),
            findings: vec![finding],
        }
    }
}

/// A whole number a fact holds, or `None` when the fact is not a whole number.
pub(crate) fn whole(value: &FactValue) -> Option<i64> {
    let number = value.number()?;
    // A fact travels as floating point (F03). Only a value that is whole, and small enough to
    // be exact there, is a whole number; anything else is not rounded into one.
    let exact = 2f64.powi(f64::MANTISSA_DIGITS.cast_signed());
    if number.fract() != 0.0 || number.abs() >= exact {
        return None;
    }
    format!("{number:.0}").parse().ok()
}

/// The default of a `fire_path` parameter with its built-in references filled in.
pub(crate) fn path_default(
    name: &str,
    param: &RecipeParam,
    pin: &PinFields,
    subject: &KbRef,
) -> Result<Option<String>, Finding> {
    let field = format!("params.{name}.default");
    let Some(default) = &param.default else {
        return Ok(None);
    };
    let ParamDefault::Text(written) = default else {
        return Err(Finding::invalid(field, "the default of a path is a path"));
    };
    let path: FirePath = written
        .parse()
        .map_err(|error: fire_types::recipe::ShapeError| {
            Finding::invalid(&field, error.to_string())
        })?;
    let mut text = String::new();
    for part in path.parts() {
        match part {
            PathPart::Text(piece) => text.push_str(piece),
            PathPart::Builtin(reference) => match pin.get(reference) {
                Some(value) => text.push_str(value),
                None => {
                    return Err(Finding::invalid(
                        field,
                        format!(
                            "`{}` is used and the pin of `{subject}` does not state it",
                            reference.as_str()
                        ),
                    ));
                }
            },
            PathPart::Param(other) => {
                return Err(Finding::invalid(
                    field,
                    format!(
                        "a path's default may hold built-in references only, not `{{{other}}}`"
                    ),
                ));
            }
        }
    }
    match path_refusal(&text) {
        None => Ok(Some(text)),
        Some(why) => Err(Finding::new(
            ActionCode::PathRefused,
            field,
            format!("`{written}` is refused: {why}"),
        )),
    }
}

/// Whether `value` is one a parameter may take: of its type, one of its `values`, inside its
/// `range`.
pub(crate) fn fits(name: &str, param: &RecipeParam, value: &ParamValue) -> Result<(), Finding> {
    let field = format!("params.{name}");
    let out_of_range =
        |detail: String| Err(Finding::new(ActionCode::ParamOutOfRange, &field, detail));
    match (param.kind, value) {
        (ParamType::Bool, ParamValue::Bool(_)) => Ok(()),
        (ParamType::Enum, ParamValue::Enum(text)) => {
            if param
                .values
                .as_ref()
                .is_some_and(|values| values.contains(text))
            {
                Ok(())
            } else {
                out_of_range(format!("`{text}` is not one of the parameter's values"))
            }
        }
        (ParamType::Int, ParamValue::Int(number)) => match param.range {
            Some(range) if (range.min..=range.max).contains(number) => Ok(()),
            Some(range) => out_of_range(format!(
                "{number} is outside {} to {}",
                range.min, range.max
            )),
            None => Err(Finding::invalid(
                field,
                "an `int` parameter states no range",
            )),
        },
        _ => Err(Finding::invalid(
            field,
            "the value is not of the parameter's type",
        )),
    }
}

/// A recipe default as a value of the parameter's type.
fn default_value(param: &RecipeParam) -> Option<ParamValue> {
    match (param.kind, param.default.as_ref()?) {
        (ParamType::Bool, ParamDefault::Bool(value)) => Some(ParamValue::Bool(*value)),
        (ParamType::Int, ParamDefault::Int(value)) => Some(ParamValue::Int(*value)),
        (ParamType::Enum, ParamDefault::Text(value)) => Some(ParamValue::Enum(value.clone())),
        _ => None,
    }
}

/// The outcome for one parameter.
enum Bound {
    Value(ParamValue, Origin),
    Missing(UnresolvedWhy, Option<FactPath>),
    Refused(Finding),
    /// Not bound, and not a refusal: a part the model does not have, or the folder of a build
    /// that is one file. Only a use of the parameter is refused (the knowledge base's
    /// R-K07-11), with these words.
    Unbound(String),
}

fn from_fact(name: &str, param: &RecipeParam, sources: &Sources<'_>, release: &Release) -> Bound {
    let Some(path) = &param.fact else {
        return Bound::Missing(UnresolvedWhy::FactNotStated, None);
    };
    let Some(found) = sources.facts.fact(path) else {
        return Bound::Missing(UnresolvedWhy::FactNotReported, Some(path.clone()));
    };
    let field = format!("params.{name}");
    let wrong = |what: &str| {
        Bound::Refused(Finding::invalid(
            &field,
            format!("the fact `{path}` is not {what}"),
        ))
    };
    let value = match (param.kind, param.reference) {
        (ParamType::Int, _) => match whole(&found) {
            Some(number) => ParamValue::Int(number),
            None => return wrong("a whole number"),
        },
        (ParamType::Bool, _) => match found {
            FactValue::Bool(value) => ParamValue::Bool(value),
            _ => return wrong("a boolean"),
        },
        (ParamType::Enum, _) => match found.text() {
            Some(text) => ParamValue::Enum(text.to_owned()),
            None => return wrong("a word"),
        },
        (ParamType::Ref, Some(RefKind::Artifact)) => match found.text() {
            Some(id) if release.artifact(id).is_some() => {
                return Bound::Value(
                    ParamValue::Artifact(KbRef::from(id)),
                    Origin::Fact(path.clone()),
                );
            }
            Some(id) => {
                return Bound::Refused(Finding::new(
                    ActionCode::ParamOutOfRange,
                    field,
                    format!("`{id}` is not a pin of the release"),
                ));
            }
            None => return wrong("an artifact's id"),
        },
        (ParamType::Ref, _) => return wrong("read by a parameter of this kind"),
    };
    match fits(name, param, &value) {
        Ok(()) => Bound::Value(value, Origin::Fact(path.clone())),
        Err(finding) => Bound::Refused(finding),
    }
}

fn from_answer(
    name: &str,
    param: &RecipeParam,
    answers: &BTreeMap<String, ParamValue>,
    origin: Origin,
) -> Bound {
    let (value, origin) = match (answers.get(name), default_value(param)) {
        (Some(answer), _) => (answer.clone(), origin),
        (None, Some(default)) => (default, Origin::Default),
        (None, None) => return Bound::Missing(UnresolvedWhy::NoDefault, None),
    };
    match fits(name, param, &value) {
        Ok(()) => Bound::Value(value, origin),
        Err(finding) => Bound::Refused(finding),
    }
}

fn bind_one(
    name: &str,
    param: &RecipeParam,
    sources: &Sources<'_>,
    release: &Release,
    pin: &PinFields,
    subject: &KbRef,
) -> Bound {
    let field = format!("params.{name}");
    // A value a declared retry changed is the value: the transform that made it was checked
    // against the parameter's range before it was chosen.
    if let Some(retried) = sources.retried.get(name) {
        return match fits(name, param, retried) {
            Ok(()) => Bound::Value(retried.clone(), Origin::Retry),
            Err(finding) => Bound::Refused(finding),
        };
    }
    let no_model = || {
        Bound::Refused(Finding::new(
            ActionCode::ParamUnresolved,
            &field,
            "the recipe is not run for a model",
        ))
    };
    match (param.kind, param.reference, param.from) {
        (ParamType::Ref, Some(RefKind::FirePath), _) => {
            match path_default(name, param, pin, subject) {
                Ok(Some(path)) => Bound::Value(ParamValue::FirePath(path), Origin::Default),
                Ok(None) => Bound::Missing(UnresolvedWhy::NoDefault, None),
                Err(finding) => Bound::Refused(finding),
            }
        }
        (ParamType::Ref, Some(RefKind::Model), _) => {
            sources.model.as_ref().map_or_else(no_model, |model| {
                Bound::Value(ParamValue::ModelFile(model.artifact.clone()), Origin::Store)
            })
        }
        (ParamType::Ref, Some(RefKind::ModelId), _) => {
            sources.model.as_ref().map_or_else(no_model, |model| {
                Bound::Value(ParamValue::ModelId(model.id.clone()), Origin::Builtin)
            })
        }
        // A part of the model: the stored file of the part of that role (the knowledge base's
        // R-K07-4). A model without it leaves the parameter unbound, and only a step or a
        // service that uses it is refused (R-K07-11): a recipe that declares a speech model's
        // codec beside the text parameters still serves a text model.
        (ParamType::Ref, Some(RefKind::ModelPart), _) => {
            let part = sources
                .model
                .as_ref()
                .zip(param.part.as_ref())
                .and_then(|(model, role)| model.parts.get(role));
            part.map_or_else(
                || {
                    Bound::Unbound(format!(
                        "the variant uses the model's part `{}`, which the planned model does \
                         not have",
                        param.part.as_deref().unwrap_or_default()
                    ))
                },
                |artifact| Bound::Value(ParamValue::ModelFile(artifact.clone()), Origin::Store),
            )
        }
        // The folder of the model's build, named by the build's main pin (D-F04-175). A build
        // that is one file has no folder: the parameter is unbound, and only a variant that
        // uses it is refused — a recipe that declares the folder beside the parameters of a
        // one-file variant still serves that variant.
        (ParamType::Ref, Some(RefKind::ModelFolder), _) => match &sources.model {
            None => no_model(),
            Some(model) if model.folder => Bound::Value(
                ParamValue::ModelFolder(model.artifact.clone()),
                Origin::Store,
            ),
            Some(_) => Bound::Unbound(
                "the variant uses the folder of the model's build, and the planned model's \
                 build is one file"
                    .to_owned(),
            ),
        },
        (ParamType::Ref, Some(RefKind::Port), _) => {
            Bound::Value(ParamValue::Port, Origin::Supervisor)
        }
        (ParamType::Ref, Some(RefKind::Service), _) => match sources.service {
            Some(instance) => Bound::Value(ParamValue::Service(instance), Origin::Supervisor),
            None => Bound::Missing(UnresolvedWhy::NotRegistered, None),
        },
        (ParamType::Ref, None, _) => {
            Bound::Refused(Finding::invalid(field, "a `ref` parameter states no `ref`"))
        }
        (_, _, ParamSource::Plan | ParamSource::Profile) => {
            from_fact(name, param, sources, release)
        }
        (ParamType::Ref, Some(RefKind::Artifact), _) => Bound::Refused(Finding::invalid(
            field,
            "an artifact parameter reads a fact, not an answer",
        )),
        (_, _, ParamSource::Brain) => from_answer(name, param, &sources.brain, Origin::Brain),
        (_, _, ParamSource::User) => from_answer(name, param, &sources.user, Origin::User),
    }
}

/// Resolves every parameter of `recipe`, in the order of their names.
///
/// A parameter that resolves is bound, used by the selected variant or not, as it always was. One
/// that does not is refused only where `used` names it: the parameters the selected variant, its
/// services and its templates reference (D-F04-154, the knowledge base's R-K07-11) — and, of a
/// parameter named only as what a conditional argument adds, only where one of its conditions is
/// not known to be false (D-F04-184). `None`: every parameter counts as used, and a recipe is
/// offered whole (D-F04-9). All refusals are returned together.
pub(crate) fn bind(
    recipe: &Recipe,
    sources: &Sources<'_>,
    release: &Release,
    used: Option<&Used>,
) -> Result<Vec<Binding>, Refused> {
    let pin = PinFields::of(release, &recipe.subject);
    let mut bindings = Vec::new();
    let mut unbound = Vec::new();
    for (name, param) in &recipe.params {
        match bind_one(name, param, sources, release, &pin, &recipe.subject) {
            Bound::Value(value, origin) => bindings.push(Binding {
                name: name.clone(),
                value,
                from: param.from,
                origin,
            }),
            other => unbound.push((name, other)),
        }
    }
    // Whether a condition holds is asked once every parameter that has a value has it: a
    // condition is a parameter like any other, and may come later in the order of names.
    let may_hold = |condition: &str| {
        bindings
            .iter()
            .find(|binding| binding.name == condition)
            .is_none_or(|binding| binding.value != ParamValue::Bool(false))
    };
    let mut refused = Refused::default();
    for (name, bound) in unbound {
        let needed = used.is_none_or(|used| used.needs(name, &may_hold));
        match bound {
            Bound::Value(..) => {}
            // Nothing the variant runs reads it: it has nothing to be refused for.
            _ if !needed => {}
            Bound::Missing(why, fact) => refused.unresolved.push(Unresolved {
                name: name.clone(),
                why,
                fact,
            }),
            Bound::Refused(finding) => refused.findings.push(finding),
            Bound::Unbound(why) => refused.findings.push(Finding::new(
                ActionCode::ParamUnresolved,
                format!("params.{name}"),
                why,
            )),
        }
    }
    if refused.is_empty() {
        Ok(bindings)
    } else {
        Err(refused)
    }
}

/// The parameters a variant names, and how (D-F04-154, D-F04-184).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Used {
    /// Named where the variant always reads it: a step, a check, a rollback, a template, a
    /// service definition, and the condition of a conditional argument.
    always: BTreeSet<String>,
    /// Named as what a conditional argument adds, with each condition it stands under.
    under: BTreeMap<String, BTreeSet<String>>,
}

impl Used {
    /// Whether the variant names the parameter at all, under a condition or not.
    pub(crate) fn names(&self, name: &str) -> bool {
        self.always.contains(name) || self.under.contains_key(name)
    }

    /// Whether a value of the parameter is needed: it is named where the variant always reads
    /// it, or as what a conditional argument adds under a condition that `may_hold` — one that
    /// is `true`, or that has no value itself and is refused for that.
    fn needs(&self, name: &str, may_hold: &dyn Fn(&str) -> bool) -> bool {
        self.always.contains(name)
            || self
                .under
                .get(name)
                .is_some_and(|conditions| conditions.iter().any(|condition| may_hold(condition)))
    }
}

/// The parameters `variant` uses (D-F04-154): every `{name}` its steps, its checks and its
/// rollback write, every parameter a conditional argument names, every placeholder of a template
/// it writes, and the same of every service definition it names. `None`: a service or a
/// template it names cannot be read, so what it uses cannot be told, and every parameter counts.
pub(crate) fn used_by(recipe: &Recipe, variant: &RecipeVariant, release: &Release) -> Option<Used> {
    let written = serde_json::to_value(variant).ok()?;
    let mut used = Used::default();
    let mut services = BTreeSet::new();
    let mut templates = BTreeSet::new();
    named(&written, None, &mut used, &mut services, &mut templates);
    for service in services {
        let definition =
            crate::class::definition(release, &recipe.subject, &KbRef::from(service.as_str()))
                .ok()?;
        let written = serde_json::to_value(&definition).ok()?;
        named(
            &written,
            None,
            &mut used,
            &mut BTreeSet::new(),
            &mut templates,
        );
    }
    for template in templates {
        let text = release.file(&template)?;
        used.always.extend(crate::check::placeholders(text).ok()?);
    }
    Some(used)
}

/// What a written recipe document names: the parameters in `{name}` and in a conditional's
/// `if`, the services a `service` step acts on, the templates a step writes. `under` is the
/// condition of the conditional argument being read, whose `then` is added only when it holds.
fn named(
    value: &serde_json::Value,
    under: Option<&str>,
    used: &mut Used,
    services: &mut BTreeSet<String>,
    templates: &mut BTreeSet<String>,
) {
    match value {
        serde_json::Value::String(text) => {
            let mut rest = text.as_str();
            while let Some(open) = rest.find('{') {
                let after = &rest[open + 1..];
                let Some(close) = after.find('}') else {
                    break;
                };
                let name = after[..close].to_owned();
                match under {
                    Some(condition) => {
                        used.under
                            .entry(name)
                            .or_default()
                            .insert(condition.to_owned());
                    }
                    None => {
                        used.always.insert(name);
                    }
                }
                rest = &after[close + 1..];
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                named(item, under, used, services, templates);
            }
        }
        serde_json::Value::Object(fields) => {
            // A conditional argument (D-F04-105): its condition is always read, and what it
            // adds is read only when the condition holds (D-F04-184).
            let condition = match (fields.get("if"), fields.get("then")) {
                (Some(serde_json::Value::String(condition)), Some(_)) if fields.len() == 2 => {
                    Some(condition.as_str())
                }
                _ => None,
            };
            if let Some(serde_json::Value::String(condition)) = fields.get("if") {
                used.always.insert(condition.clone());
            }
            if fields.get("kind").and_then(serde_json::Value::as_str) == Some("service")
                && let Some(serde_json::Value::String(service)) = fields.get("service")
            {
                services.insert(service.clone());
            }
            if let Some(serde_json::Value::String(template)) = fields.get("template") {
                templates.insert(template.clone());
            }
            for (name, item) in fields {
                let under = if name == "then" {
                    condition.or(under)
                } else {
                    under
                };
                named(item, under, used, services, templates);
            }
        }
        _ => {}
    }
}

/// The reference one whole value is, when it is one.
pub(crate) const fn reference_of(value: &Value) -> Option<&fire_types::recipe::ParamRef> {
    match value {
        Value::Ref(reference) => Some(reference),
        Value::Literal(_) => None,
    }
}

/// The parameter one whole value is, when it is a parameter of the recipe.
fn param_of(value: &Value) -> Option<&str> {
    match value {
        Value::Ref(reference) => own_param(reference),
        Value::Literal(_) => None,
    }
}

/// The recipe's parameter a reference names, when it is not one of a definition's own.
fn own_param(reference: &fire_types::recipe::ParamRef) -> Option<&str> {
    ServiceRef::of(reference)
        .is_none()
        .then(|| reference.name())
}

/// The parameters a service's `exec` uses as one whole argument or environment value.
fn used_in_exec(exec: &fire_types::service::ServiceExec) -> Vec<&str> {
    exec.args
        .iter()
        .filter_map(|item| match item {
            ArgvItem::Value(value) => param_of(value),
            // A reference added only under a condition is still handed to the program when it
            // holds (D-F04-105).
            ArgvItem::If(conditional) => param_of(&conditional.then),
            // A reference after a prefix is handed to the program as much as a whole one is
            // (D-F04-172).
            ArgvItem::Prefixed(prefixed) => own_param(&prefixed.reference),
        })
        .chain(
            exec.env
                .values()
                .filter_map(|value| value.reference().and_then(own_param)),
        )
        .collect()
}

/// Checks that what the plan was computed for reaches the engine (D-F04-15).
///
/// For a `serve` recipe of an engine: every service a variant registers or starts must use, as
/// one whole argument or environment value of its `exec`, a parameter that reads each fact
/// `serve` says must be applied — the context, the sequences, and in a plan that splits the
/// layers on the device (D-F04-104). The number of sequences is exempt only where the engine's
/// article states `capabilities.batching: none`. A fact nobody reads is
/// `PLAN_FACT_NOT_APPLIED`, with the fact's path as its field.
///
/// A recipe of another verb, and a `serve` recipe of a runtime — which is no slot of a plan,
/// so no plan was computed for it — are not held to this.
pub fn plan_facts_applied(
    recipe: &Recipe,
    variant: &RecipeVariant,
    release: &Release,
    serve: &ServeFacts,
) -> Vec<Finding> {
    let article = release.article(recipe.subject.as_str());
    let engine = article.is_none_or(|article| article.article_type == ArticleType::Engine);
    if recipe.verb != Verb::Serve || !engine {
        return Vec::new();
    }
    let no_batching = article
        .and_then(|article| article.meta.field("capabilities"))
        .and_then(|capabilities| capabilities.get("batching"))
        .and_then(serde_json::Value::as_str)
        == Some("none");

    let mut findings = Vec::new();
    for step in variant.steps.iter().chain(&variant.verify) {
        let RecipeStep::Service(service) = step else {
            continue;
        };
        let Ok(definition) = definition(release, &recipe.subject, &service.service) else {
            continue;
        };
        let used = definition
            .exec
            .as_ref()
            .map(used_in_exec)
            .unwrap_or_default();
        for field in serve.applied() {
            if field == ServeFacts::SEQUENCES && no_batching {
                continue;
            }
            let applied = recipe.params.iter().any(|(name, param)| {
                param
                    .fact
                    .as_ref()
                    .is_some_and(|read| read.as_str() == field)
                    && used.contains(&name.as_str())
            });
            if !applied && findings.iter().all(|found: &Finding| found.field != field) {
                findings.push(Finding::new(
                    ActionCode::PlanFactNotApplied,
                    field,
                    format!(
                        "the service `{}` is started without a parameter that reads `{field}`",
                        service.service
                    ),
                ));
            }
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fact_is_a_whole_number_only_when_it_is_one() {
        assert_eq!(whole(&FactValue::Number(4.0)), Some(4));
        assert_eq!(whole(&FactValue::Number(-2.0)), Some(-2));
        assert_eq!(whole(&FactValue::Number(0.0)), Some(0));
        // Never rounded, never taken from something that is not a number.
        assert_eq!(whole(&FactValue::Number(4.5)), None);
        assert_eq!(whole(&FactValue::Number(f64::NAN)), None);
        assert_eq!(whole(&FactValue::Number(1e300)), None);
        assert_eq!(whole(&FactValue::Text("4".to_owned())), None);
        assert_eq!(whole(&FactValue::Bool(true)), None);
    }
}
