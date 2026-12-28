// SPDX-License-Identifier: Apache-2.0
//! Fire's own check of a recipe against the release (spec F04, D-F04-6).
//!
//! The knowledge base's validator ran before the release was signed. Fire does not rely on
//! that: a validator with a bug, or a release compiled by other tools, must not be what stands
//! between a recipe and a machine. Every refusal names its field and its code, a refused
//! recipe is not offered, and the release still loads.

use std::collections::{BTreeMap, BTreeSet};

use fire_kb::Release;
use fire_types::ActionCode;
use fire_types::recipe::{
    AltDo, AltWith, Alternative, ArgvItem, ArtifactRef, Bound, Env, EnvValue, FirePath, HostPort,
    HttpExpect, HttpRequest, JsonEq, MultipartValue, OsSetting, OsSettingStep, ParamDefault,
    ParamRef, ParamType, PathPart, Prefixed, Recipe, RecipeParam, RecipeStep, RecipeVariant,
    RefKind, Rollback, RunExpect, SettingValue, TemplateValue, Value, WriteDest,
};
use fire_types::service::{
    DeviceIdentifier, DeviceOrder, ProgramPath, ServiceDefinition, ServiceRef,
};

/// How many words a `contains_any` test compares, at most (D-F04-118).
const SCHEMA_WORDS: usize = 8;
/// How many further members it reads, at most.
const SCHEMA_OR_PATHS: usize = 4;

use crate::alt::{HALF, MINUS};
use crate::class::definition;
use crate::effects::Limits;
use crate::finding::{Finding, word};
use crate::members::names;
use crate::params::path_default;
use crate::subst::{PinFields, Place, path_refusal};

/// Whether `text` is shaped like a parameter's name.
fn is_name(text: &str) -> bool {
    let mut bytes = text.bytes();
    bytes.next().is_some_and(|first| first.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The placeholders of a template, each once, in the order they first appear.
///
/// A placeholder is `{name}`; `{{` stands for one `{` and `}}` for one `}`; any other brace is
/// an error, and so is a template that is not text.
pub(crate) fn placeholders(template: &[u8]) -> Result<Vec<String>, String> {
    let text = std::str::from_utf8(template).map_err(|_| "the template is not text".to_owned())?;
    let mut names: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(['{', '}']) {
        let tail = &rest[at..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            rest = &tail["{{".len()..];
            continue;
        }
        let name = tail
            .strip_prefix('{')
            .and_then(|inner| inner.split_once('}'))
            .map(|(name, _)| name)
            .filter(|name| is_name(name))
            .ok_or_else(|| "the template holds a brace that opens no placeholder".to_owned())?;
        if !names.iter().any(|found| found == name) {
            names.push(name.to_owned());
        }
        rest = &tail[name.len() + "{}".len()..];
    }
    Ok(names)
}

/// The first `ref: model` parameter of `path`, a folder a step keeps, that does not stand as one
/// whole component: written where its neighbours are not a `/` or the path's two ends (D-F04-176;
/// `models/derived/import-{model}` is one). `is_model` says which names are such parameters.
pub(crate) fn model_not_whole<'p>(
    path: &'p FirePath,
    is_model: &dyn Fn(&str) -> bool,
) -> Option<&'p str> {
    let parts = path.parts();
    parts.iter().enumerate().find_map(|(at, part)| {
        let PathPart::Param(name) = part else {
            return None;
        };
        if !is_model(name) {
            return None;
        }
        let before = at
            .checked_sub(1)
            .and_then(|before| parts.get(before))
            .is_none_or(|before| matches!(before, PathPart::Text(text) if text.ends_with('/')));
        let after = parts
            .get(at + 1)
            .is_none_or(|after| matches!(after, PathPart::Text(text) if text.starts_with('/')));
        (!(before && after)).then_some(*name)
    })
}

/// Where every folder a `run` step keeps lies (D-F04-176).
pub(crate) const KEPT_ROOT: &str = "models/";

/// What a `ref: model` parameter stands as when a kept folder's path is checked: sixteen
/// characters, as the first sixteen of a pin's SHA-256 are.
pub(crate) const KEPT_MODEL_STAND_IN: &str = "abcdefabcdefabcd";

/// The values a parameter may give a path, for the check of D-F04-13. `None`: the parameter
/// is not of a kind a path may hold.
fn path_values(
    name: &str,
    param: &RecipeParam,
    pin: &PinFields,
    recipe: &Recipe,
) -> Option<Vec<String>> {
    match (param.kind, param.reference) {
        (ParamType::Enum, _) => param.values.clone(),
        (ParamType::Int, _) => {
            // A whole number is written in digits, so it can complete a reserved name only as
            // one digit; the two ends and every single digit inside the range stand for all.
            let range = param.range?;
            let mut values = vec![range.min.to_string(), range.max.to_string()];
            values.extend(
                (0..=9)
                    .filter(|digit| (range.min..=range.max).contains(digit))
                    .map(|digit: i64| digit.to_string()),
            );
            values.dedup();
            Some(values)
        }
        (ParamType::Ref, Some(RefKind::FirePath)) => {
            // A default that is refused is reported where it is declared.
            Some(
                path_default(name, param, pin, &recipe.subject)
                    .ok()
                    .flatten()
                    .into_iter()
                    .collect(),
            )
        }
        _ => None,
    }
}

struct Checker<'a> {
    recipe: &'a Recipe,
    release: &'a Release,
    limits: &'a Limits,
    pin: PinFields,
    findings: Vec<Finding>,
}

impl<'a> Checker<'a> {
    fn invalid(&mut self, field: impl Into<String>, detail: impl Into<String>) {
        self.findings.push(Finding::invalid(field, detail));
    }

    fn param(&self, name: &str) -> Option<&'a RecipeParam> {
        self.recipe.params.get(name)
    }

    fn params(&mut self) {
        let recipe = self.recipe;
        for (name, param) in &recipe.params {
            let field = format!("params.{name}");
            if !is_name(name) {
                self.invalid(&field, "not a parameter's name");
            }
            // Fire finds a service's own references by name; a name that meant two things
            // would be a parameter nobody can tell from them.
            let own = format!("{{{name}}}")
                .parse::<ParamRef>()
                .ok()
                .and_then(|r| ServiceRef::of(&r));
            let is_port = param.reference == Some(RefKind::Port);
            if own.is_some_and(|own| own != ServiceRef::Port || !is_port) {
                self.invalid(&field, "the name is one a service fills in itself");
            }
            match param.kind {
                ParamType::Enum => {
                    let values = param.values.as_deref().unwrap_or_default();
                    if values.is_empty() {
                        self.invalid(format!("{field}.values"), "an `enum` states no values");
                    }
                    if let Some(default) = &param.default
                        && !matches!(default, ParamDefault::Text(text) if values.contains(text))
                    {
                        self.invalid(format!("{field}.default"), "not one of the values");
                    }
                }
                ParamType::Int => match param.range {
                    None => self.invalid(format!("{field}.range"), "an `int` states no range"),
                    Some(range) if range.min > range.max => {
                        self.invalid(format!("{field}.range"), "the range is empty");
                    }
                    Some(range) => {
                        if let Some(default) = &param.default
                            && !matches!(default, ParamDefault::Int(n) if (range.min..=range.max).contains(n))
                        {
                            self.invalid(format!("{field}.default"), "outside the range");
                        }
                    }
                },
                ParamType::Bool => {
                    if !matches!(param.default, None | Some(ParamDefault::Bool(_))) {
                        self.invalid(format!("{field}.default"), "not a boolean");
                    }
                }
                ParamType::Ref => match param.reference {
                    None => self.invalid(format!("{field}.ref"), "a `ref` states no kind"),
                    Some(RefKind::FirePath) => {
                        match path_default(name, param, &self.pin, &recipe.subject) {
                            Ok(Some(_)) => {}
                            Ok(None) => {
                                self.invalid(
                                    format!("{field}.default"),
                                    "a path states no default",
                                );
                            }
                            Err(finding) => self.findings.push(finding),
                        }
                    }
                    Some(_) => {}
                },
            }
        }
    }

    fn artifact(&mut self, artifact: &ArtifactRef, field: &str) {
        match artifact {
            ArtifactRef::Id(id) if self.release.artifact(id.as_str()).is_some() => {}
            ArtifactRef::Id(id) => {
                self.invalid(field, format!("`{id}` is not a pin of the release"));
            }
            // What a variant downloads must be known before a value is: the consent it needs
            // is computed from its pins (D-F04-48).
            ArtifactRef::Param(reference) => self.invalid(
                field,
                format!(
                    "the artifact is named through the parameter `{}`",
                    reference.name()
                ),
            ),
        }
    }

    fn file(&mut self, path: &str, field: &str) {
        if self.release.file(path).is_none() {
            self.invalid(field, format!("`{path}` is not a file of the release"));
        }
    }

    /// A form's part that is the text of a file of the release (D-F04-167): listed, as a
    /// `body_ref` is, and UTF-8, because a form's field is text.
    fn text_file(&mut self, path: &str, field: &str) {
        match self.release.file(path) {
            None => self.invalid(field, format!("`{path}` is not a file of the release")),
            Some(bytes) if std::str::from_utf8(bytes).is_err() => self.invalid(
                field,
                format!("`{path}` is not UTF-8 text, and a form's field is text"),
            ),
            Some(_) => {}
        }
    }

    /// The parts of a form that are files of the release (D-F04-152, D-F04-167).
    fn form(&mut self, parts: Option<&BTreeMap<String, MultipartValue>>, field: &str) {
        for (part, value) in parts.into_iter().flatten() {
            match value {
                MultipartValue::Artifact(sent) => {
                    self.artifact(&sent.artifact, &format!("{field}.multipart.{part}"));
                }
                MultipartValue::Text(text) => {
                    self.text_file(
                        &text.text_ref,
                        &format!("{field}.multipart.{part}.text_ref"),
                    );
                }
                MultipartValue::Written(_) => {}
            }
        }
    }

    fn service(&mut self, service: &fire_types::KbRef, field: &str) -> Option<ServiceDefinition> {
        match definition(self.release, &self.recipe.subject, service) {
            Ok(definition) => Some(definition),
            Err(why) => {
                self.invalid(field, why);
                None
            }
        }
    }

    /// One whole value of an argument array or an environment.
    fn value(&mut self, value: &Value, place: Place, secret: bool, field: &str) {
        let Value::Ref(reference) = value else {
            return;
        };
        let name = reference.name();
        if place == Place::Service
            && let Some(own) = ServiceRef::of(reference)
        {
            if own == ServiceRef::UpstreamKey && !secret {
                self.invalid(field, "the per-start secret is never an argument");
            }
            return;
        }
        let Some(param) = self.param(name) else {
            self.invalid(
                field,
                format!("`{{{name}}}` names no parameter of the recipe"),
            );
            return;
        };
        let refused = match (param.kind, param.reference) {
            (ParamType::Bool, _) => Some("a `bool`, which is only ever a condition"),
            (ParamType::Ref, Some(RefKind::Artifact)) => Some("an artifact"),
            (ParamType::Ref, Some(RefKind::Service)) => Some("a service instance"),
            (ParamType::Ref, Some(RefKind::Port)) if place == Place::Run => {
                Some("a port, which only a service's start has")
            }
            _ => None,
        };
        if let Some(what) = refused {
            self.invalid(
                field,
                format!("the parameter `{name}` is {what}, which may not stand here"),
            );
        }
    }

    /// A literal followed by one reference (D-F04-172). The reference is held to the rules of a
    /// whole argument, and is never the per-start secret: that is one whole environment value
    /// and nothing else, so that it stands in no argument and beside no text.
    fn prefixed(&mut self, prefixed: &Prefixed, place: Place, field: &str) {
        if place == Place::Service
            && ServiceRef::of(&prefixed.reference) == Some(ServiceRef::UpstreamKey)
        {
            self.invalid(
                field,
                "the per-start secret is one whole environment value, never the end of a prefixed one",
            );
            return;
        }
        self.value(
            &Value::Ref(prefixed.reference.clone()),
            place,
            false,
            &format!("{field}.ref"),
        );
    }

    fn argv(&mut self, items: &[ArgvItem], place: Place, field: &str) {
        for (position, item) in items.iter().enumerate() {
            let here = format!("{field}.{position}");
            match item {
                ArgvItem::Value(value) => self.value(value, place, false, &here),
                ArgvItem::Prefixed(prefixed) => self.prefixed(prefixed, place, &here),
                ArgvItem::If(conditional) => {
                    let is_bool = self
                        .param(&conditional.condition)
                        .is_some_and(|param| param.kind == ParamType::Bool);
                    if !is_bool {
                        self.invalid(
                            &here,
                            format!(
                                "`{}` is not a `bool` parameter of the recipe",
                                conditional.condition
                            ),
                        );
                    }
                    // A literal or one reference, held to the rules of any argument (D-F04-105).
                    match &conditional.then {
                        Value::Literal(literal) if literal.as_str().is_empty() => {
                            self.invalid(here, "a conditional element adds nothing");
                        }
                        then => self.value(then, place, false, &format!("{here}.then")),
                    }
                }
            }
        }
    }

    fn env(&mut self, env: &Env, place: Place, field: &str) {
        for (name, value) in env {
            let here = format!("{field}.{name}");
            if name.is_empty() || name.contains(['=', '\0']) {
                self.invalid(&here, "not a name an environment can hold");
            }
            match value {
                EnvValue::Value(value) => self.value(value, place, true, &here),
                EnvValue::Prefixed(prefixed) => self.prefixed(prefixed, place, &here),
            }
        }
    }

    /// A path, for every value its parameters may take (D-F04-13).
    fn path(&mut self, path: &FirePath, field: &str) {
        self.path_of(path, field, false);
    }

    /// The folder a `run` step keeps (D-F04-176): a path like any other, under `models/`, in
    /// which a `ref: model` parameter may stand — as the first sixteen characters of its pin's
    /// SHA-256, so that two builds of one model never meet in one folder.
    fn kept_path(&mut self, path: &FirePath, field: &str) {
        let recipe = self.recipe;
        let is_model = |name: &str| {
            recipe
                .params
                .get(name)
                .is_some_and(|param| param.reference == Some(RefKind::Model))
        };
        if let Some(name) = model_not_whole(path, &is_model) {
            self.findings.push(Finding::new(
                ActionCode::PathRefused,
                field,
                format!(
                    "`{}` writes the model `{{{name}}}` as part of a component, and it stands as \
                     one whole",
                    path.as_str()
                ),
            ));
            return;
        }
        self.path_of(path, field, true);
    }

    fn path_of(&mut self, path: &FirePath, field: &str, kept: bool) {
        let mut texts = vec![String::new()];
        for part in path.parts() {
            let values: Vec<String> = match part {
                PathPart::Text(piece) => vec![piece.to_owned()],
                PathPart::Builtin(reference) => {
                    if let Some(value) = self.pin.get(reference) {
                        vec![value.to_owned()]
                    } else {
                        let detail = format!(
                            "`{}` is used and the pin of `{}` does not state it",
                            reference.as_str(),
                            self.recipe.subject
                        );
                        self.invalid(field, detail);
                        return;
                    }
                }
                PathPart::Param(name) => {
                    let values = self.param(name).map(|param| {
                        if kept && param.reference == Some(RefKind::Model) {
                            // Any pin's digest: sixteen characters a path may hold.
                            Some(vec![KEPT_MODEL_STAND_IN.to_owned()])
                        } else {
                            path_values(name, param, &self.pin, self.recipe)
                        }
                    });
                    match values {
                        Some(Some(values)) => values,
                        Some(None) => {
                            self.invalid(
                                field,
                                format!("the parameter `{name}` is not of a kind a path may hold"),
                            );
                            return;
                        }
                        None => {
                            self.invalid(
                                field,
                                format!("`{{{name}}}` names no parameter of the recipe"),
                            );
                            return;
                        }
                    }
                }
            };
            if texts.len().saturating_mul(values.len()) > self.limits.path_combinations {
                self.invalid(
                    field,
                    "the path has more combinations of values than Fire checks",
                );
                return;
            }
            texts = texts
                .iter()
                .flat_map(|text| values.iter().map(move |value| format!("{text}{value}")))
                .collect();
        }
        for text in texts {
            if kept && !text.starts_with(KEPT_ROOT) {
                self.findings.push(Finding::new(
                    ActionCode::PathRefused,
                    field,
                    format!(
                        "`{}` can become `{text}`, and a folder a step keeps lies under `{KEPT_ROOT}`",
                        path.as_str()
                    ),
                ));
                return;
            }
            if let Some(why) = path_refusal(&text) {
                self.findings.push(Finding::new(
                    ActionCode::PathRefused,
                    field,
                    format!(
                        "`{}` can become `{text}`, which is refused: {why}",
                        path.as_str()
                    ),
                ));
                return;
            }
        }
    }

    fn run_expect(&mut self, expect: &RunExpect, field: &str) {
        for (name, capture) in &expect.capture {
            if !is_name(name) || self.param(name).is_some() {
                self.invalid(
                    format!("{field}.capture.{name}"),
                    "a capture is named like a parameter; a captured value is never substituted",
                );
            }
            // A pattern that cannot be read is refused here, not when a run reaches it.
            if let Err(why) = fire_kb::pattern::Search::compile(&capture.matches) {
                self.invalid(format!("{field}.capture.{name}.matches"), why);
            }
        }
        if let Some(assert) = &expect.assert
            && !expect.capture.contains_key(&assert.captured)
        {
            self.invalid(
                format!("{field}.assert.captured"),
                format!("`{}` is not a capture of this step", assert.captured),
            );
        }
    }

    fn request(&mut self, request: &HttpRequest, field: &str) {
        if !request.path.starts_with('/') {
            self.invalid(format!("{field}.path"), "the path does not start with `/`");
        }
        if let Some(body) = &request.body_ref {
            self.file(body, &format!("{field}.body_ref"));
        }
        self.form(request.multipart.as_ref(), field);
    }

    /// What an answer that is not JSON must be: never beside `json`, and at least a byte.
    fn body_expect(&mut self, expect: &HttpExpect, field: &str) {
        if let Some(body) = &expect.body {
            if expect.json.is_some() {
                self.invalid(
                    format!("{field}.body"),
                    "an answer is JSON or it is not: `body` is never stated with `json`",
                );
            }
            if body.min_bytes == 0 {
                self.invalid(
                    format!("{field}.body.min_bytes"),
                    "an answer that is not JSON is at least one byte",
                );
            }
        }
    }

    fn http_expect(&mut self, expect: &HttpExpect, field: &str) {
        self.body_expect(expect, field);
        let Some(json) = &expect.json else {
            return;
        };
        let stated = [
            json.non_empty.is_some(),
            json.eq.is_some(),
            json.gte.is_some(),
            json.lte.is_some(),
            !json.contains_any.is_empty(),
        ];
        if stated.iter().filter(|stated| **stated).count() != 1 {
            self.invalid(
                format!("{field}.json"),
                "exactly one test is made of a member",
            );
        }
        // A word is found in one of several members, and nothing else reads them (D-F04-118).
        if !json.or_paths.is_empty() && json.contains_any.is_empty() {
            self.invalid(
                format!("{field}.json.or_paths"),
                "further members are read only to find a word in them (`contains_any`)",
            );
        }
        if json.contains_any.len() > SCHEMA_WORDS || json.or_paths.len() > SCHEMA_OR_PATHS {
            self.invalid(
                format!("{field}.json"),
                format!(
                    "at most {SCHEMA_WORDS} words and {SCHEMA_OR_PATHS} further members are compared"
                ),
            );
        }
        for word in &json.contains_any {
            if word.is_empty() || word.parse::<ParamRef>().is_ok() {
                self.invalid(
                    format!("{field}.json.contains_any"),
                    format!("`{word}` is not a word: a word is literal text, never a parameter"),
                );
            }
        }
        let reference = |checker: &mut Self, name: &str, number: bool| {
            let fits =
                checker
                    .param(name)
                    .is_some_and(|param| match (param.kind, param.reference) {
                        (ParamType::Int, _) => true,
                        (ParamType::Enum | ParamType::Bool, _)
                        | (ParamType::Ref, Some(RefKind::ModelId)) => !number,
                        _ => false,
                    });
            if !fits {
                checker.invalid(
                    format!("{field}.json"),
                    format!("`{{{name}}}` is not a parameter an answer can be compared with"),
                );
            }
        };
        if let Some(JsonEq::Value(Value::Ref(found))) = &json.eq {
            reference(self, found.name(), false);
        }
        for bound in [&json.gte, &json.lte].into_iter().flatten() {
            if let Bound::Param(found) = bound {
                reference(self, found.name(), true);
            }
        }
    }

    /// The definition a step registers or starts: its references are this recipe's parameters
    /// or the service's own (D-F04-35).
    fn exec(&mut self, definition: &ServiceDefinition, field: &str) {
        if definition.ready.is_empty() {
            self.invalid(
                format!("{field}.ready"),
                "the service states no `ready` probe",
            );
        }
        for probe in definition.ready.iter().chain(&definition.proof) {
            if let Some(body) = &probe.http.body_ref {
                self.file(body, &format!("{field}.body_ref"));
            }
            // A probe's form is checked as a check's is: a text part names a file of the
            // release that is text (D-F04-167; F10, D-F10-107).
            for (part, value) in probe.http.multipart.iter().flatten() {
                if let MultipartValue::Text(text) = value {
                    self.text_file(
                        &text.text_ref,
                        &format!("{field}.multipart.{part}.text_ref"),
                    );
                }
            }
            if probe.http.body_ref.is_some() && probe.http.multipart.is_some() {
                self.invalid(
                    format!("{field}.http"),
                    "a probe's body is a file or a form, never both",
                );
            }
            self.body_expect(&probe.expect, &format!("{field}.expect"));
        }
        let Some(exec) = &definition.exec else {
            return;
        };
        // A program or a container, exactly one (the knowledge base's K07, D-K07-31).
        if exec.bin.is_some() == exec.container.is_some() {
            self.invalid(
                format!("{field}.exec"),
                "a service runs exactly one of a program and a container",
            );
        }
        // A container's shared memory is a size the signed schema bounds (spec F10, D-F10-124).
        if let Some(size) = exec
            .container
            .as_ref()
            .and_then(|container| container.shm_mib)
            && !(1..=fire_types::service::SHM_MIB_MAX).contains(&size)
        {
            self.invalid(
                format!("{field}.exec.container.shm_mib"),
                format!(
                    "a container's shared memory is 1 to {} MiB, and {size} is stated",
                    fire_types::service::SHM_MIB_MAX
                ),
            );
        }
        // The form of the secret's file is for a program that is told where that file is
        // (spec F10, D-F10-142).
        if exec.key_file.is_some() && !names(exec, ServiceRef::UpstreamKeyFile) {
            self.invalid(
                format!("{field}.exec.key_file"),
                "the form of the secret's file is stated, and no value is `{upstream_key_file}`",
            );
        }
        // Every program the definition states, one per family where it states several
        // (D-F04-103): each is a path checked for every value its parameters may take.
        for (family, path) in exec.bin.iter().flat_map(ProgramPath::paths) {
            let at = family.map_or_else(
                || format!("{field}.exec.bin"),
                |family| format!("{field}.exec.bin.{family}"),
            );
            self.path(path, &at);
        }
        self.argv(&exec.args, Place::Service, &format!("{field}.exec.args"));
        self.env(&exec.env, Place::Service, &format!("{field}.exec.env"));
        // Each backend's selector: one device and nothing to name, or an identifier handed in a
        // variable of its own that the definition does not also state (D-F10-63).
        for (backend, select) in &definition.devices {
            let at = format!("{field}.devices.{}", backend.as_str());
            let takes_one = matches!(
                select.identifier,
                Some(DeviceIdentifier::Uuid | DeviceIdentifier::VulkanIndex)
            );
            let shape_holds = match select.order {
                DeviceOrder::Single => select.identifier.is_none() && select.env.is_none(),
                _ => select.identifier.is_some() && takes_one == select.env.is_some(),
            };
            if !shape_holds {
                self.invalid(
                    at.clone(),
                    "one device names nothing; an identifier is handed in a variable, and `none` in none",
                );
            }
            if let Some(name) = &select.env
                && exec.env.keys().any(|own| own.eq_ignore_ascii_case(name))
            {
                self.invalid(
                    format!("{at}.env"),
                    format!("`{name}` is the device selector's, and the definition states it too"),
                );
            }
        }
    }

    #[allow(clippy::too_many_lines)] // One arm per step kind: the list is the vocabulary.
    fn step(&mut self, step: &RecipeStep, field: &str) {
        match step {
            RecipeStep::Fetch(step) => self.artifact(&step.artifact, &format!("{field}.artifact")),
            RecipeStep::Unpack(step) => {
                self.artifact(&step.artifact, &format!("{field}.artifact"));
                for (position, also) in step.also.iter().enumerate() {
                    self.artifact(also, &format!("{field}.also.{position}"));
                }
                // An archive laid over the others is a pin, and none of them (D-F04-170).
                for (position, over) in step.over.iter().enumerate() {
                    let here = format!("{field}.over.{position}");
                    self.artifact(over, &here);
                    if over == &step.artifact || step.also.contains(over) {
                        self.invalid(
                            here,
                            "an archive laid over the others is neither `artifact` nor one of `also`",
                        );
                    }
                }
                self.path(&step.dest, &format!("{field}.dest"));
                if let Some(into) = &step.also_into {
                    self.path(into, &format!("{field}.also_into"));
                    if step.also.is_empty() {
                        self.invalid(
                            format!("{field}.also_into"),
                            "a folder for further archives, and the step unpacks none",
                        );
                    }
                }
            }
            RecipeStep::Run(step) => {
                self.path(&step.bin, &format!("{field}.bin"));
                self.argv(&step.args, Place::Run, &format!("{field}.args"));
                self.env(&step.env, Place::Run, &format!("{field}.env"));
                if let Some(expect) = &step.expect {
                    self.run_expect(expect, &format!("{field}.expect"));
                }
                // The folder a step keeps is a path under `models/` (D-F04-176).
                if let Some(keep_as) = &step.keep_as {
                    self.kept_path(keep_as, &format!("{field}.keep_as"));
                }
            }
            RecipeStep::WriteFile(step) => {
                match self.release.file(&step.template).map(placeholders) {
                    None => self.file(&step.template, &format!("{field}.template")),
                    Some(Err(why)) => self.invalid(format!("{field}.template"), why),
                    Some(Ok(names)) => {
                        for name in names {
                            if !step.params.contains_key(&name) && self.param(&name).is_none() {
                                self.invalid(
                                    format!("{field}.template"),
                                    format!(
                                        "`{{{name}}}` names no value of the step or the recipe"
                                    ),
                                );
                            }
                        }
                    }
                }
                for (name, value) in &step.params {
                    if let TemplateValue::Value(Value::Ref(found)) = value
                        && self.param(found.name()).is_none()
                    {
                        self.invalid(
                            format!("{field}.params.{name}"),
                            format!("`{found}` names no parameter of the recipe"),
                        );
                    }
                }
                match &step.dest {
                    WriteDest::Path(path) => self.path(path, &format!("{field}.dest")),
                    WriteDest::Config(config) => {
                        let declared = self
                            .release
                            .article(self.recipe.subject.as_str())
                            .and_then(|article| article.meta.field("config_paths"))
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|paths| {
                                paths.iter().any(|path| {
                                    path.get("id").and_then(serde_json::Value::as_str)
                                        == Some(config.config.as_str())
                                })
                            });
                        if !declared {
                            self.invalid(
                                format!("{field}.dest"),
                                format!(
                                    "the subject's article declares no configuration path `{}`",
                                    config.config
                                ),
                            );
                        }
                    }
                }
            }
            RecipeStep::Service(step) => {
                if let Some(definition) = self.service(&step.service, &format!("{field}.service")) {
                    self.exec(&definition, &format!("{field}.service"));
                }
            }
            RecipeStep::Probe(step) => self.condition(&step.expect, &format!("{field}.expect")),
            RecipeStep::HttpCheck(step) => {
                self.service(&step.service, &format!("{field}.service"));
                self.request(&step.request, &format!("{field}.request"));
                self.http_expect(&step.expect, &format!("{field}.expect"));
            }
            RecipeStep::Benchmark(step) => {
                self.service(&step.service, &format!("{field}.service"));
                let carried = self.release.bench().items.iter().any(|profile| {
                    profile.get("id").and_then(serde_json::Value::as_str)
                        == Some(step.profile.as_str())
                });
                if !carried {
                    self.invalid(
                        format!("{field}.profile"),
                        format!(
                            "the release carries no benchmark profile `{}`",
                            step.profile
                        ),
                    );
                }
            }
            RecipeStep::Wait(step) => self.condition(&step.until, &format!("{field}.until")),
            RecipeStep::Link(step) => {
                // A link names the stored file of the recipe's model and a place under Fire's
                // roots: never a path found on the machine (D-F04-85).
                let wanted = [
                    ("source", &step.source, RefKind::Model),
                    ("into", &step.into, RefKind::FirePath),
                ];
                for (name, found, kind) in wanted {
                    match self.param(found.name()) {
                        None => self.invalid(
                            format!("{field}.{name}"),
                            format!("`{found}` names no parameter of the recipe"),
                        ),
                        Some(param) if param.reference != Some(kind) => self.invalid(
                            format!("{field}.{name}"),
                            format!("`{found}` is not a `ref: {}` parameter", word(&kind)),
                        ),
                        Some(_) => {}
                    }
                }
            }
            RecipeStep::PyEnv(step) => {
                self.artifact(&step.lock, &format!("{field}.lock"));
                self.artifact(&step.tool, &format!("{field}.tool"));
                // An interpreter and where its program is are stated together (D-F04-174).
                if let Some(interpreter) = &step.interpreter {
                    self.artifact(interpreter, &format!("{field}.interpreter"));
                }
                if step.interpreter.is_some() != step.interpreter_bin.is_some() {
                    self.invalid(
                        format!("{field}.interpreter"),
                        "an interpreter and the path of its program are stated together or not at all",
                    );
                }
                if let Some(dest) = &step.dest {
                    self.path(dest, &format!("{field}.dest"));
                }
            }
            RecipeStep::Container(step) => {
                self.artifact(&step.image, &format!("{field}.image"));
                // A container a step runs is no service: nothing in it has a value only a
                // service's start has (D-F04-131).
                self.argv(&step.run.args, Place::Run, &format!("{field}.run.args"));
                self.env(&step.run.env, Place::Run, &format!("{field}.run.env"));
                for (position, volume) in step.run.volumes.iter().enumerate() {
                    self.path(
                        &volume.source,
                        &format!("{field}.run.volumes.{position}.source"),
                    );
                }
                // A port it publishes is a number: a `ref: port` has a value only when a
                // service starts, and a container as a service is F10's (D-F04-131).
                for (position, port) in step.run.ports.iter().enumerate() {
                    if let HostPort::Param(found) = &port.host {
                        self.invalid(
                            format!("{field}.run.ports.{position}.host"),
                            format!(
                                "`{found}` is a parameter; a container a step runs publishes a \
                                 port it names by its number"
                            ),
                        );
                    }
                }
                if let Some(expect) = &step.expect {
                    self.run_expect(expect, &format!("{field}.expect"));
                }
            }
            RecipeStep::Pkg(step) => {
                if let Some(repo) = &step.repo {
                    self.artifact(repo, &format!("{field}.repo"));
                }
            }
            RecipeStep::Installer(step) => {
                self.artifact(&step.artifact, &format!("{field}.artifact"));
                self.argv(&step.args, Place::Run, &format!("{field}.args"));
            }
            RecipeStep::OsSetting(step) => {
                if let Some((part, why)) = setting_refusal(step) {
                    self.invalid(format!("{field}.{part}"), why);
                }
            }
            RecipeStep::Ask(_) | RecipeStep::Reboot(_) => {}
        }
    }

    fn condition(&mut self, condition: &fire_types::kb::Predicate, field: &str) {
        if let Err(why) = fire_kb::predicate::check_patterns(condition) {
            self.invalid(field, why);
        }
    }

    fn alternative(&mut self, variant: &RecipeVariant, alternative: &Alternative, field: &str) {
        if let Some(when) = &alternative.when {
            self.condition(when, &format!("{field}.when"));
        }
        if alternative.action == AltDo::SwitchVariant {
            let to = alternative.to.as_deref().unwrap_or_default();
            let known = if to.contains('/') {
                self.release.recipe(to).is_some()
            } else {
                to != variant.id && self.recipe.variants.iter().any(|other| other.id == to)
            };
            if !known {
                self.invalid(
                    format!("{field}.to"),
                    format!("`{to}` names no other variant and no recipe"),
                );
            }
        }
        let Some(with) = &alternative.with else {
            return;
        };
        if alternative.action != AltDo::Retry || with.len() != 1 {
            self.invalid(
                format!("{field}.with"),
                "a retry changes exactly one parameter",
            );
        }
        for (name, change) in with {
            let fits = self
                .param(name)
                .is_some_and(|param| match (param.kind, change) {
                    (ParamType::Bool, AltWith::Bool(_)) => true,
                    (ParamType::Int, AltWith::Word(word)) => {
                        word == HALF
                            || word
                                .strip_prefix(MINUS)
                                .is_some_and(|by| by.parse::<u32>().is_ok_and(|by| by > 0))
                    }
                    (ParamType::Enum, AltWith::Word(word)) => param
                        .values
                        .as_ref()
                        .is_some_and(|values| values.contains(word)),
                    _ => false,
                });
            if !fits {
                self.invalid(
                    format!("{field}.with.{name}"),
                    "not a change this parameter can take",
                );
            }
        }
    }

    fn variant(&mut self, variant: &RecipeVariant) {
        let field = format!("variants.{}", variant.id);
        self.condition(&variant.when, &format!("{field}.when"));
        if variant.steps.is_empty() {
            self.invalid(format!("{field}.steps"), "a variant has at least one step");
        }
        let rollback: &[RecipeStep] = match &variant.rollback {
            Rollback::Auto => &[],
            Rollback::Steps(steps) => steps,
        };
        let lists = [
            ("steps", variant.steps.as_slice()),
            ("verify", variant.verify.as_slice()),
            ("rollback", rollback),
        ];
        let mut ids = BTreeSet::new();
        for (list, steps) in lists {
            for step in steps {
                let here = format!("{field}.{list}.{}", step.id());
                if !ids.insert(step.id()) {
                    self.invalid(
                        format!("{here}.id"),
                        "the step's id repeats inside the variant",
                    );
                }
                self.step(step, &here);
            }
        }
        // A kernel line takes effect at the next start, and a later step may rest on it:
        // a `boot_param` with no `reboot` after it is a run that never sees its own change
        // (D-F04-83).
        for (position, step) in variant.steps.iter().enumerate() {
            if let RecipeStep::OsSetting(setting) = step
                && setting.setting == OsSetting::BootParam
                && !variant.steps[position + 1..]
                    .iter()
                    .any(|later| matches!(later, RecipeStep::Reboot(_)))
            {
                self.invalid(
                    format!("{field}.steps.{}", step.id()),
                    "a kernel parameter with no `reboot` step after it",
                );
            }
        }
        for (step, declared) in &variant.on_failure {
            let here = format!("{field}.on_failure.{step}");
            if !ids.contains(step.as_str()) {
                self.invalid(&here, "the key names no step of the variant");
            }
            let mut alts = BTreeSet::new();
            for alternative in declared {
                let at = format!("{here}.{}", alternative.alt);
                if !alts.insert(alternative.alt.as_str()) {
                    self.invalid(&at, "the alternative's id repeats");
                }
                self.alternative(variant, alternative, &at);
            }
        }
    }
}

/// The characters a setting's text may hold: nothing that could end a line, open a section or
/// begin a second key in the file it is written to (D-F04-83).
fn setting_text(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|found| found.is_ascii_alphanumeric() || " ._-/:~,+@".contains(found))
}

/// A name of letters, digits and `_`, not beginning with a digit.
fn variable(key: &str) -> bool {
    key.chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && key
            .chars()
            .all(|found| found.is_ascii_alphanumeric() || found == '_')
}

/// Words of letters, digits, `-` and `_`, joined by `separator`, exactly `parts` of them.
fn words(key: &str, separator: char, parts: usize) -> bool {
    let split: Vec<&str> = key.split(separator).collect();
    split.len() == parts
        && split.iter().all(|word| {
            !word.is_empty()
                && word
                    .chars()
                    .all(|found| found.is_ascii_alphanumeric() || "-_@.".contains(found))
        })
}

/// Whether `key` is a user name: `[a-z_][a-z0-9_-]*`, at most
/// [`ACCOUNT_CHARS`](crate::effects::ACCOUNT_CHARS) characters.
fn account(key: &str) -> bool {
    let mut characters = key.chars();
    key.len() <= crate::effects::ACCOUNT_CHARS
        && characters
            .next()
            .is_some_and(|first| first.is_ascii_lowercase() || first == '_')
        && characters
            .all(|rest| rest.is_ascii_lowercase() || rest.is_ascii_digit() || "_-".contains(rest))
}

/// The power plans a recipe may name (D-F04-83).
pub(crate) const POWER_PLANS: [&str; 3] = ["performance", "balanced", "power_saver"];

/// Why a setting's `key` and `value` are not what its kind takes (D-F04-83), or `None`.
pub(crate) fn setting_refusal(step: &OsSettingStep) -> Option<(&'static str, String)> {
    let key = step.key.as_str();
    let key_fits = match step.setting {
        OsSetting::UserEnv | OsSetting::LaunchdEnv => variable(key),
        OsSetting::RegistryValue => key.rsplit_once(':').is_some_and(|(subkey, name)| {
            !subkey.is_empty()
                && !subkey.starts_with('\\')
                && !name.is_empty()
                && setting_text(&subkey.replace('\\', "/"))
                && setting_text(name)
        }),
        OsSetting::Sysctl => key.split('.').count() >= 2 && words(key, '.', key.split('.').count()),
        OsSetting::SystemdDropin => words(key, '/', 3),
        OsSetting::KernelModuleOption => words(key, '.', 2),
        OsSetting::BootParam | OsSetting::GroupMember => {
            !key.is_empty()
                && key
                    .chars()
                    .all(|found| found.is_ascii_alphanumeric() || "._-".contains(found))
        }
        OsSetting::PowerPlan => POWER_PLANS.contains(&key),
        // An account: a user name of the system (the knowledge base's D-K04-1, D-K04-12).
        OsSetting::Lingering => account(key),
    };
    if !key_fits {
        return Some((
            "key",
            format!(
                "`{key}` is not a key a `{}` setting takes",
                word(&step.setting)
            ),
        ));
    }
    let takes_value = !matches!(
        step.setting,
        OsSetting::GroupMember | OsSetting::PowerPlan | OsSetting::Lingering
    );
    match (&step.value, takes_value) {
        (Some(_), false) => Some(("value", "this kind of setting takes no value".to_owned())),
        (None, true) => Some(("value", "the setting states no value".to_owned())),
        (Some(SettingValue::Text(text)), true) if text.contains(['{', '}']) => Some((
            "value",
            "a setting's value is a literal: a reference is not substituted into it".to_owned(),
        )),
        (Some(SettingValue::Text(text)), true) if !setting_text(text) => Some((
            "value",
            "the value holds a character that could end a line or begin another key".to_owned(),
        )),
        _ => None,
    }
}

/// Checks `recipe` against the release it came from. Empty: nothing is refused.
///
/// Refused, each with its field: an id that is not `<subject>/<verb>`; a parameter that is not
/// the shape its type asks for; a step id that repeats inside a variant; a reference that
/// names neither a declared parameter nor a built-in the subject's pin states; a parameter
/// standing where its kind may not; an artifact that is not a pin of the release, or that is
/// named through a parameter; a service the release does not carry for the recipe's subject,
/// or whose definition names a parameter the recipe does not declare; a `template`, a
/// `body_ref`, a form's `text_ref` or a benchmark profile the release does not carry, or a
/// `text_ref` that is not UTF-8 (D-F04-168); a path that leaves its root
/// for some value its parameters may take; a capture named like a parameter; an `on_failure`
/// key that names no step; a `switch_variant` that names no variant; a `retry` whose change
/// its parameter cannot take.
pub fn check(recipe: &Recipe, release: &Release) -> Vec<Finding> {
    check_with(recipe, release, &Limits::default())
}

/// [`check`], with the limits a test tightens.
pub fn check_with(recipe: &Recipe, release: &Release, limits: &Limits) -> Vec<Finding> {
    let mut checker = Checker {
        recipe,
        release,
        limits,
        pin: PinFields::of(release, &recipe.subject),
        findings: Vec::new(),
    };
    let id = format!("{}/{}", recipe.subject, word(&recipe.verb));
    if recipe.id.as_str() != id {
        checker.invalid("id", format!("the id is not `{id}`"));
    }
    for (list, conditions) in [
        ("requires", &recipe.requires),
        ("conflicts", &recipe.conflicts),
    ] {
        for (position, condition) in conditions.iter().enumerate() {
            checker.condition(condition, &format!("{list}.{position}"));
        }
    }
    checker.params();
    if recipe.variants.is_empty() {
        checker.invalid("variants", "a recipe has at least one variant");
    }
    let mut ids = BTreeSet::new();
    for variant in &recipe.variants {
        if !ids.insert(variant.id.as_str()) {
            checker.invalid(
                format!("variants.{}.id", variant.id),
                "the variant's id repeats",
            );
        }
        checker.variant(variant);
    }
    checker.findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_names_its_placeholders_and_nothing_else_has_a_brace() {
        assert_eq!(
            placeholders(
                b"{{ \"dir\": \"{engine_dir}\", \"n\": {threads}, \"again\": {threads} }}"
            ),
            Ok(vec!["engine_dir".to_owned(), "threads".to_owned()])
        );
        assert_eq!(placeholders(b"no placeholder"), Ok(Vec::new()));
        for refused in ["{", "}", "{Threads}", "{a b}", "{pin.build}", "{}", "{{{"] {
            assert!(placeholders(refused.as_bytes()).is_err(), "{refused}");
        }
        assert!(placeholders(&[0xff, 0xfe]).is_err());
    }
}
