// SPDX-License-Identifier: Apache-2.0
//! A step becomes an action, and only an action is carried out (spec F04, D-F04-16, D-F04-20).
//!
//! **This file is the one place in the workspace that makes an [`Action`]**; a test of
//! `fire-types` reads every source and fails when another names the constructor. An action is
//! made here from a recipe that passes Fire's own check, a variant [`select`] chose, and
//! parameters that all resolved — or it is not made. There is no function from text to an
//! action.
//!
//! The preview a person is shown is derived from the same actions that will run, and so is
//! the digest a plan records: [`preview`], [`canonical`] and [`digest`] take the list and read
//! nothing else of the recipe.
//!
//! [`select`]: crate::select

use std::collections::BTreeMap;

use fire_kb::{Facts, Release};
use fire_types::action::{
    Action, ActionBody, ActionParts, ActionPreview, Binding, ContainerMount, JsonTest,
    LaunchPreview, ParamValue, PublishedPort, ResolvedHttpExpect, WriteTarget,
};
use fire_types::confine::Launched;
use fire_types::kb::{ArtifactPin, Backend, DraftingStatement, FactPath, PinKind, Sha256Hex};
use fire_types::recipe::{
    ArtifactRef, Bound, ContainerGpus, FirePath, HttpExpect, JsonEq, LinkStep, Literal, OsSetting,
    PkgManager, Recipe, RecipeStep, Rollback, ServiceOp, TemplateValue, Value, WriteDest,
    WriteFileStep, Written,
};
use fire_types::service::{
    DeviceChoice, DeviceIdentifier, DeviceKeyKind, DeviceOrder, Drafter, Drafting, MemoryClaimMode,
    ProgramPath, RecordedExec, ResolvedValue, ServedWith, ServiceDefinition, ServiceExec,
    ServiceProbe, ServiceSpec, Whole,
};
use fire_types::{
    ActionCode, BuiltinAction, CatalogFolderFile, ContainerRuntime, KbRef, SafetyClass, StepKind,
    StepPhase, StepRef, UndoKind,
};

use crate::check::{check, placeholders};
use crate::class::{definition, download_facts, step_class};
use crate::finding::Finding;
use fire_types::ServeFacts;

use crate::params::{ModelSource, Refused, Sources, bind, plan_facts_applied};

/// The fact the class rules' best device is read from (D-F04-117).
const BEST_DEVICE: &str = "summary.best_device_id";
/// Every card's stable id, in the profile's order.
const CARD_IDS: &str = "gpus[all].id";
/// The container runtimes the machine has, by kind, in the probe's order (spec F02, D-F02-55).
const INSTALLED_RUNTIMES: &str = "os.container.installed";
/// Whether the Vulkan loader is there, as the probe says (spec F02, D-F02-56).
const VULKAN_LOADER: &str = "os.runtimes.vulkan_loader.status";
/// The word the probe writes for a runtime that is not there.
const MISSING: &str = "missing";
/// The best card's bus address (spec F02, D-F02-8).
const BEST_BUS_ADDRESS: &str = "gpus[best].pci.address";

/// A plan that states nothing of what its memory rests on.
const NOT_STATED: ServeFacts = ServeFacts {
    context: None,
    sequences: None,
    layers_on_device: None,
    split: None,
};
use crate::select::Selection;
use crate::subst::{PinFields, Place, Scope};

/// What [`resolve`] built for one recipe.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// The id of the variant the actions were resolved from.
    pub variant: String,
    /// Every parameter of the recipe with its value and where the value came from, in the
    /// order of their names.
    pub bindings: Vec<Binding>,
    /// The actions, in the order they are carried out: the variant's `steps`, then its
    /// `verify` — and last its own `rollback` steps, of phase `rollback`, which a run never
    /// carries out and an undo does (D-F04-132).
    pub actions: Vec<Action>,
}

fn nothing_drafted() -> Drafting {
    Drafting {
        method: Drafting::NONE.to_owned(),
        drafter: None,
    }
}

/// A parameter's value as an article writes it. `None`: it is no word, number or yes or no.
fn value_text(value: &ParamValue) -> Option<String> {
    match value {
        ParamValue::Enum(word) => Some(word.clone()),
        ParamValue::Int(number) => Some(number.to_string()),
        ParamValue::Bool(yes) => Some(yes.to_string()),
        _ => None,
    }
}

/// One recipe being resolved.
struct Builder<'a> {
    recipe: &'a Recipe,
    /// The selected variant: a `py_env` finds the step that unpacked its tool in it.
    variant: &'a fire_types::recipe::RecipeVariant,
    release: &'a Release,
    sources: &'a Sources<'a>,
    scope: Scope<'a>,
    /// The backend the selected variant states its build runs on (D-F04-117).
    backend: Option<Backend>,
}

impl Builder<'_> {
    fn slot(&self, field: &str) -> Result<String, Finding> {
        self.sources.slot.map(str::to_owned).ok_or_else(|| {
            Finding::new(
                ActionCode::ParamUnresolved,
                field,
                "the step names a service and the recipe is not run for a slot",
            )
        })
    }

    /// The folder a `run` step keeps, with a model written as its pin's digest (D-F04-176).
    fn kept(&self, keep_as: Option<&FirePath>, field: &str) -> Result<Option<String>, Finding> {
        keep_as
            .map(|path| {
                self.scope
                    .kept(path, &format!("{field}.keep_as"), &|artifact| {
                        self.release
                            .artifact(artifact.as_str())
                            .map(|entry| entry.pin.sha256.clone())
                    })
            })
            .transpose()
    }

    fn pin(&self, artifact: &ArtifactRef, field: &str) -> Result<Box<ArtifactPin>, Finding> {
        crate::class::pin(self.release, artifact)
            .map(|pin| Box::new(pin.clone()))
            .ok_or_else(|| {
                Finding::invalid(field, format!("`{artifact}` is not a pin of the release"))
            })
    }

    fn definition(&self, service: &KbRef, field: &str) -> Result<ServiceDefinition, Finding> {
        definition(self.release, &self.recipe.subject, service)
            .map_err(|why| Finding::invalid(field, why))
    }

    /// What the engine is started to serve: the values the plan's memory was computed for,
    /// as F06 states them. They are typed, so there is nothing here to parse or to round.
    fn served(&self, field: &str) -> Result<ServedWith, Finding> {
        let serve = self.sources.serve.unwrap_or(NOT_STATED);
        let Some(sequences) = serve.sequences else {
            return Err(Finding::new(
                ActionCode::ParamUnresolved,
                field,
                "the plan does not state how many sequences it was computed for",
            ));
        };
        if sequences < 1 {
            return Err(Finding::new(
                ActionCode::ParamOutOfRange,
                field,
                format!("the fact `{}` is not at least one", ServeFacts::SEQUENCES),
            ));
        }
        Ok(ServedWith {
            context: serve.context,
            sequences,
        })
    }

    /// The program the definition states for the machine the plan is for: its one path, or the
    /// path for the profile's `os.family` (D-F04-103). A definition that names none for that
    /// family contradicts the variant that registers it on that family.
    fn program<'p>(&self, bin: &'p ProgramPath, field: &str) -> Result<&'p FirePath, Finding> {
        let at = format!("{field}.exec.bin");
        if let ProgramPath::One(path) = bin {
            return Ok(path);
        }
        let family = "os.family"
            .parse::<FactPath>()
            .ok()
            .and_then(|path| self.sources.facts.fact(&path))
            .and_then(|value| value.text().map(str::to_owned))
            .ok_or_else(|| {
                Finding::invalid(
                    &at,
                    "the service names a program per system, and this machine's system is not known",
                )
            })?;
        bin.for_family(&family).ok_or_else(|| {
            Finding::invalid(&at, format!("the service names no program for `{family}`"))
        })
    }

    /// What an instance is registered as: the definition with every reference to a parameter
    /// of this recipe filled in (D-F04-35).
    fn spec(&self, definition: &ServiceDefinition, field: &str) -> Result<ServiceSpec, Finding> {
        let missing =
            |what: &str| Finding::invalid(field, format!("the service states no `{what}`"));
        let exec = definition.exec.as_ref().ok_or_else(|| missing("exec"))?;
        let model = self.sources.model.as_ref().ok_or_else(|| {
            Finding::new(
                ActionCode::ParamUnresolved,
                field,
                "a service is registered for a model and the recipe is not run for one",
            )
        })?;
        let claim = match definition.memory_claim {
            Some(MemoryClaimMode::Planner) => self.sources.claim.clone(),
            Some(MemoryClaimMode::None) | None => None,
        };
        let recorded = RecordedExec {
            bin: match &exec.bin {
                Some(bin) => self
                    .scope
                    .path(self.program(bin, field)?, &format!("{field}.exec.bin"))?,
                None => String::new(),
            },
            container: exec
                .container
                .as_ref()
                .map(|container| self.instance_container(container, field))
                .transpose()?,
            args: self
                .scope
                .argv(&exec.args, Place::Service, &format!("{field}.exec.args"))?,
            env: self
                .scope
                .env(&exec.env, Place::Service, &format!("{field}.exec.env"))?,
            key_file: exec.key_file.clone(),
        };
        let drafting = self.drafting(definition, &recorded, model);
        Ok(ServiceSpec {
            definition: definition.id.clone(),
            engine: self.recipe.subject.clone(),
            slot: self.slot(field)?,
            model: model.id.clone(),
            artifact: model.artifact.clone(),
            exec: recorded,
            ready: self.probes(&definition.ready, &format!("{field}.ready"))?,
            proof: self.probes(&definition.proof, &format!("{field}.proof"))?,
            stop: definition.stop.ok_or_else(|| missing("stop"))?,
            restart: definition.restart.ok_or_else(|| missing("restart"))?,
            serve: self.served(field)?,
            claim,
            api: definition.api.clone().ok_or_else(|| missing("api"))?,
            device: self.device(definition, exec, field)?,
            // What network its processes use, as the definition states it: what each start of
            // the instance asks the launcher for (spec F10, D-F10-65).
            network: definition
                .hardening
                .as_ref()
                .and_then(|hardening| hardening.network),
            drafting,
            // An install Fire did not make is not resolved here yet (spec F10, D-F10-130):
            // `select` keeps every external definition out of a plan.
            external: None,
        })
    }

    /// How the engine is started to draft tokens (spec F06, D-F06-114): what the engine's article
    /// states of this service, or, where it states nothing, that it is started with the build's
    /// part that drafts, as `recorded`. `None`: neither, and nothing is said of drafting.
    fn drafting(
        &self,
        definition: &ServiceDefinition,
        recorded: &RecordedExec,
        model: &ModelSource,
    ) -> Option<Drafting> {
        let stated = self
            .release
            .article(self.recipe.subject.as_str())
            .and_then(|article| DraftingStatement::of(&article.meta, definition.id.as_str()));
        let Some(stated) = stated else {
            let drafter = self.drafter(Drafting::PART, recorded, model)?;
            return Some(Drafting {
                method: Drafting::DRAFT_MODEL.to_owned(),
                drafter: Some(drafter),
            });
        };
        let unstated = Drafting {
            method: Drafting::UNSTATED.to_owned(),
            drafter: None,
        };
        let Ok(statement) = stated else {
            return Some(unstated);
        };
        let (method, part) = match statement {
            DraftingStatement::Always { method, part } => (Some(method), part),
            DraftingStatement::ByParam {
                param,
                methods,
                part,
            } => {
                let value = self.scope.value(&param).and_then(value_text);
                (value.and_then(|value| methods.get(&value).cloned()), part)
            }
        };
        let drafter = part
            .as_deref()
            .and_then(|role| self.drafter(role, recorded, model));
        Some(match method {
            None => unstated,
            // It drafts with a file, and is started without one.
            Some(_) if part.is_some() && drafter.is_none() => nothing_drafted(),
            Some(method) if method == Drafting::NONE => nothing_drafted(),
            Some(method) => Drafting { method, drafter },
        })
    }

    /// The model's part of `role`, when the engine is started with it.
    fn drafter(&self, role: &str, recorded: &RecordedExec, model: &ModelSource) -> Option<Drafter> {
        let artifact = model.parts.get(role)?;
        let is_it = |value: &ResolvedValue| matches!(value.split(), (_, Whole::Stored(stored)) if stored == artifact);
        if !recorded.args.iter().chain(recorded.env.values()).any(is_it) {
            return None;
        }
        let entry = self.release.artifact(artifact.as_str())?;
        Some(Drafter {
            artifact: artifact.clone(),
            sha256: entry.pin.sha256.clone(),
        })
    }

    /// The container an instance runs as (spec F10, D-F10-81, D-F10-102): on Linux only, on the
    /// runtime the profile reports first, the image by the pin's digest. Elsewhere a container
    /// runs inside a machine the runtime manages, whose memory and cards cannot be checked.
    fn instance_container(
        &self,
        container: &fire_types::service::ContainerExec,
        field: &str,
    ) -> Result<fire_types::service::RecordedContainer, Finding> {
        let at = format!("{field}.exec.container");
        if self.text("os.family").as_deref() != Some("linux") {
            return Err(Finding::new(
                ActionCode::LifecycleNotBuilt,
                at,
                "a service that runs as a container is started on Linux only",
            ));
        }
        let pin = self.pin(&ArtifactRef::Id(container.image.clone()), &at)?;
        let digest = format!("sha256:{}", pin.sha256);
        let image = pin.image.as_deref().ok_or_else(|| {
            Finding::invalid(
                &at,
                format!("the pin `{}` is not a container image", pin.id),
            )
        })?;
        let name = image.split_once('@').map_or(image, |(name, _)| name);
        if image
            .split_once('@')
            .is_some_and(|(_, stated)| stated != digest)
            || name.is_empty()
            || name.starts_with('-')
        {
            return Err(Finding::invalid(
                &at,
                format!(
                    "the pin `{}` names an image that is not the one its digest pins",
                    pin.id
                ),
            ));
        }
        Ok(fire_types::service::RecordedContainer {
            runtime: self.runtime(&at)?,
            image: container.image.clone(),
            reference: format!("{name}@{digest}"),
            port: container.port,
            gpus: container.gpus == Some(fire_types::service::ContainerGpus::All),
            shm_mib: container.shm_mib,
        })
    }

    /// A `py_env` (D-F04-160 … D-F04-162): the tool's runtime article's array, the folder its
    /// earlier unpack made, a lock the release ships, and the folder under `envs/` it becomes.
    fn py_env(
        &self,
        step: &fire_types::recipe::PyEnvStep,
        field: &str,
    ) -> Result<ActionBody, Finding> {
        let parts = crate::pyenv::parts(self.release, self.variant, step)
            .map_err(|why| Finding::new(ActionCode::StepKindNotBuilt, field, why))?;
        let tool_folder = self
            .scope
            .path(&parts.unpack.dest, &format!("{field}.tool"))?;
        let dest = match &step.dest {
            Some(dest) => self.scope.path(dest, &format!("{field}.dest"))?,
            None => format!("envs/{}", step.env),
        };
        if !dest.starts_with("envs/") || crate::subst::path_refusal(&dest).is_some() {
            return Err(Finding::new(
                ActionCode::PathRefused,
                format!("{field}.dest"),
                "an environment is built only under `envs`",
            ));
        }
        let (interpreter, interpreter_bin) = parts
            .interpreter
            .map(|(pin, bin)| (Box::new(pin.clone()), bin))
            .unzip();
        Ok(ActionBody::PyEnv {
            env: step.env.clone(),
            python: step.python.clone(),
            lock: Box::new(parts.lock.clone()),
            tool: Box::new(parts.tool.clone()),
            tool_folder,
            args: parts.args,
            program: parts.program,
            interpreter,
            interpreter_bin,
            dest,
        })
    }

    /// A fact of the machine as text, where the facts state one.
    fn text(&self, fact: &str) -> Option<String> {
        fact.parse::<FactPath>()
            .ok()
            .and_then(|path| self.sources.facts.fact(&path))
            .and_then(|value| value.text().map(str::to_owned))
    }

    /// Every card's stable id, in the profile's order.
    fn cards(&self) -> Vec<String> {
        CARD_IDS
            .parse::<FactPath>()
            .ok()
            .and_then(|path| self.sources.facts.fact(&path))
            .map(|value| match value {
                fire_kb::FactValue::List(ids) => ids
                    .iter()
                    .filter_map(|id| id.text().map(str::to_owned))
                    .collect(),
                _ => Vec::new(),
            })
            .unwrap_or_default()
    }

    /// The one device the instance is started on (D-F04-117): none when the plan runs on the
    /// processor, when the variant states no backend, or when the machine has one card at most;
    /// otherwise the plan's best card, by the identifier the definition's selector takes for the
    /// variant's backend — or a refusal, never every card.
    fn device(
        &self,
        definition: &ServiceDefinition,
        exec: &ServiceExec,
        field: &str,
    ) -> Result<Option<DeviceChoice>, Finding> {
        let Some(backend) = self.backend else {
            return Ok(None);
        };
        let cards = self.cards();
        let Some(device) = self
            .text(BEST_DEVICE)
            .filter(|device| cards.contains(device))
        else {
            return Ok(None);
        };
        if cards.len() < 2 {
            return Ok(None);
        }
        let at = format!("{field}.devices.{}", backend.as_str());
        let refused = |why: &str| {
            Finding::new(
                ActionCode::DeviceNotSelectable,
                &at,
                format!(
                    "the machine has {} cards and the plan is for `{device}`: {why}",
                    cards.len()
                ),
            )
        };
        let Some(select) = definition.devices.get(&backend) else {
            return Err(refused(&format!(
                "the service states no way to select one for `{}`, so the engine would use every card",
                backend.as_str()
            )));
        };
        if select.order == DeviceOrder::Single {
            return Ok(None);
        }
        let (identifier, fact) = match select.identifier {
            Some(DeviceIdentifier::Uuid) => (DeviceIdentifier::Uuid, "gpus[best].uuid"),
            Some(DeviceIdentifier::VulkanIndex) => {
                (DeviceIdentifier::VulkanIndex, "gpus[best].vulkan_uuid")
            }
            Some(DeviceIdentifier::None) | None => {
                return Err(refused("the engine exposes nothing to select one card by"));
            }
        };
        let (key, key_kind) = match self.text(fact) {
            Some(key) => (key, None),
            // A Vulkan UUID is read through the loader. Where the loader is not there yet — the
            // plan's own install puts it in place — the card is named by its bus address, and
            // each start finds it there in the loader's list (D-F04-145, F10 D-F10-85).
            None if identifier == DeviceIdentifier::VulkanIndex
                && self.text(VULKAN_LOADER).as_deref() == Some(MISSING) =>
            {
                let Some(address) = self.text(BEST_BUS_ADDRESS) else {
                    return Err(refused(&format!(
                        "the profile states neither `{fact}` nor `{BEST_BUS_ADDRESS}`"
                    )));
                };
                (address, Some(DeviceKeyKind::BusAddress))
            }
            None => return Err(refused(&format!("the profile does not state `{fact}`"))),
        };
        let Some(env) = select.env.clone() else {
            return Err(Finding::invalid(
                format!("{at}.env"),
                "a selector that takes an identifier names no environment variable",
            ));
        };
        if exec.env.keys().any(|name| name.eq_ignore_ascii_case(&env)) {
            return Err(Finding::invalid(
                format!("{field}.exec.env"),
                format!("`{env}` is the device selector's, and the definition states it too"),
            ));
        }
        Ok(Some(DeviceChoice {
            device,
            backend,
            identifier,
            key,
            key_kind,
            env,
        }))
    }

    /// A definition's probes with every expectation concrete: a parameter of the recipe is
    /// replaced by its value, so that an instance's record holds nothing that still has to be
    /// read from a recipe (spec F10, D-F10-15). The shape stays the definition's.
    fn probes(&self, probes: &[ServiceProbe], field: &str) -> Result<Vec<ServiceProbe>, Finding> {
        let refused = |name: &str| {
            Finding::invalid(
                field,
                format!("the parameter `{name}` is not a value an answer can be compared with"),
            )
        };
        let number = |bound: &Option<Bound>| -> Result<Option<Bound>, Finding> {
            let Some(Bound::Param(reference)) = bound else {
                return Ok(bound.clone());
            };
            match self.scope.value(reference.name()) {
                Some(ParamValue::Int(value)) => {
                    Ok(Some(Bound::Number(serde_json::Number::from(*value))))
                }
                _ => Err(refused(reference.name())),
            }
        };
        let literal = |text: &str, name: &str| {
            text.parse::<Literal>()
                .map(|literal| JsonEq::Value(Value::Literal(literal)))
                .map_err(|_| refused(name))
        };
        probes
            .iter()
            .map(|probe| {
                // A form, and an answer that is not JSON, are asked and compared by the
                // supervisor at every start (spec F10, D-F10-97): the probe is recorded as the
                // definition states it, its artifacts by their pins.
                let mut probe = probe.clone();
                let Some(json) = &mut probe.expect.json else {
                    return Ok(probe);
                };
                if let Some(JsonEq::Value(Value::Ref(reference))) = &json.eq {
                    let name = reference.name();
                    let resolved = match self.scope.value(name) {
                        Some(ParamValue::Int(value)) => {
                            JsonEq::Number(serde_json::Number::from(*value))
                        }
                        Some(ParamValue::Bool(value)) => JsonEq::Bool(*value),
                        Some(ParamValue::Enum(value)) => literal(value, name)?,
                        Some(ParamValue::ModelId(id)) => literal(id.as_str(), name)?,
                        _ => return Err(refused(name)),
                    };
                    json.eq = Some(resolved);
                }
                json.gte = number(&json.gte)?;
                json.lte = number(&json.lte)?;
                Ok(probe)
            })
            .collect()
    }

    /// Where a further archive's one folder is unpacked, relative to the unpack's folder: at it
    /// or under it, never beside it (D-F04-120). `None`: the step does not say.
    fn also_into(
        &self,
        step: &fire_types::recipe::UnpackStep,
        field: &str,
    ) -> Result<Option<String>, Finding> {
        let Some(into) = &step.also_into else {
            return Ok(None);
        };
        let dest = self.scope.path(&step.dest, field)?;
        let into = self.scope.path(into, field)?;
        if into == dest {
            return Ok(Some(String::new()));
        }
        match into.strip_prefix(&format!("{dest}/")) {
            Some(inside) => Ok(Some(inside.to_owned())),
            None => Err(Finding::new(
                ActionCode::PathRefused,
                field,
                format!("`{into}` is not a folder of the unpack's destination `{dest}`"),
            )),
        }
    }

    /// The one test an `http_check` makes, with every reference filled in.
    fn expect(&self, expect: &HttpExpect, field: &str) -> Result<ResolvedHttpExpect, Finding> {
        let Some(json) = &expect.json else {
            // An answer that is not JSON is compared by its media type and its least length
            // (D-F04-152); with neither, by its status alone.
            return Ok(ResolvedHttpExpect {
                status: expect.status,
                path: None,
                test: None,
                or_paths: Vec::new(),
                body: expect.body.clone(),
            });
        };
        let refused = |name: &str| {
            Finding::invalid(
                field,
                format!("the parameter `{name}` is not a value an answer can be compared with"),
            )
        };
        let number = |bound: &Bound| match bound {
            Bound::Number(number) => Ok(number.clone()),
            Bound::Param(reference) => match self.scope.value(reference.name()) {
                Some(ParamValue::Int(value)) => Ok(serde_json::Number::from(*value)),
                _ => Err(refused(reference.name())),
            },
        };
        let mut tests = Vec::new();
        if json.non_empty.is_some() {
            tests.push(JsonTest::NonEmpty);
        }
        match &json.eq {
            None => {}
            Some(JsonEq::Bool(value)) => tests.push(JsonTest::Eq(Written::Bool(*value))),
            Some(JsonEq::Number(value)) => tests.push(JsonTest::Eq(Written::Number(value.clone()))),
            Some(JsonEq::Value(Value::Literal(text))) => {
                tests.push(JsonTest::Eq(Written::Text(text.as_str().to_owned())));
            }
            Some(JsonEq::Value(Value::Ref(reference))) => {
                tests.push(JsonTest::Eq(match self.scope.value(reference.name()) {
                    Some(ParamValue::Int(value)) => {
                        Written::Number(serde_json::Number::from(*value))
                    }
                    Some(ParamValue::Enum(value)) => Written::Text(value.clone()),
                    Some(ParamValue::Bool(value)) => Written::Bool(*value),
                    Some(ParamValue::ModelId(id)) => Written::Text(id.as_str().to_owned()),
                    _ => return Err(refused(reference.name())),
                }));
            }
        }
        if let Some(bound) = &json.gte {
            tests.push(JsonTest::Gte(number(bound)?));
        }
        if let Some(bound) = &json.lte {
            tests.push(JsonTest::Lte(number(bound)?));
        }
        if !json.contains_any.is_empty() {
            tests.push(JsonTest::ContainsAny(json.contains_any.clone()));
        }
        let test = tests.pop();
        if test.is_none() || !tests.is_empty() {
            return Err(Finding::invalid(
                field,
                "exactly one test is made of a member of an answer",
            ));
        }
        Ok(ResolvedHttpExpect {
            status: expect.status,
            path: Some(json.path.clone()),
            test,
            or_paths: json.or_paths.clone(),
            body: None,
        })
    }

    /// The value of every placeholder of a template, and where the file is written.
    fn write_file(&self, step: &WriteFileStep, field: &str) -> Result<ActionBody, Finding> {
        let template = self.release.file(&step.template).ok_or_else(|| {
            Finding::invalid(format!("{field}.template"), "not a file of the release")
        })?;
        let names = placeholders(template)
            .map_err(|why| Finding::invalid(format!("{field}.template"), why))?;
        let mut values = BTreeMap::new();
        for name in names {
            let here = format!("{field}.params.{name}");
            let from_recipe = |name: &str| {
                self.scope.value(name).cloned().ok_or_else(|| {
                    Finding::invalid(
                        &here,
                        format!("`{{{name}}}` names no value of the step or the recipe"),
                    )
                })
            };
            let value = match step.params.get(&name) {
                Some(TemplateValue::Bool(value)) => ParamValue::Bool(*value),
                Some(TemplateValue::Int(value)) => ParamValue::Int(*value),
                Some(TemplateValue::Value(Value::Ref(reference))) => from_recipe(reference.name())?,
                Some(TemplateValue::Value(Value::Literal(_))) => {
                    return Err(Finding::new(
                        ActionCode::StepKindNotBuilt,
                        here,
                        "a template value written out as text is not carried out by this build",
                    ));
                }
                None => from_recipe(&name)?,
            };
            if matches!(value, ParamValue::Port | ParamValue::Service(_)) {
                return Err(Finding::invalid(
                    here,
                    "a value only a start has cannot be written to a file",
                ));
            }
            values.insert(name, value);
        }
        let dest = match &step.dest {
            WriteDest::Path(path) => {
                WriteTarget::StateRoot(self.scope.path(path, &format!("{field}.dest"))?)
            }
            WriteDest::Config(config) => {
                let path = config_path(self.release, &self.recipe.subject, &config.config, self.sources.facts)
                    .ok_or_else(|| {
                        Finding::new(
                            ActionCode::PathRefused,
                            format!("{field}.dest"),
                            format!(
                                "the article of `{}` declares no configuration path `{}` for this system",
                                self.recipe.subject, config.config
                            ),
                        )
                    })?;
                WriteTarget::Config {
                    id: config.config.clone(),
                    path,
                }
            }
        };
        Ok(ActionBody::WriteFile {
            template: step.template.clone(),
            format: step.format,
            values,
            dest,
        })
    }

    /// A `link`: the model's stored file, by its artifact, into a path under `engines`,
    /// `envs` or `models` (D-F04-130). No path found on the machine is in the action.
    fn link(&self, step: &LinkStep, field: &str) -> Result<ActionBody, Finding> {
        let model = match self.scope.value(step.source.name()) {
            Some(ParamValue::ModelFile(artifact)) => artifact.clone(),
            Some(_) => {
                return Err(Finding::invalid(
                    format!("{field}.source"),
                    "the source of a link is the stored file of a model, a `ref: model` parameter",
                ));
            }
            None => {
                return Err(Finding::new(
                    ActionCode::ParamUnresolved,
                    format!("{field}.source"),
                    format!(
                        "`{}` has no value: the recipe is run for no model",
                        step.source.name()
                    ),
                ));
            }
        };
        let into = match self.scope.value(step.into.name()) {
            Some(ParamValue::FirePath(path)) => path.clone(),
            _ => {
                return Err(Finding::invalid(
                    format!("{field}.into"),
                    "where a link goes is a path under Fire's roots, a `ref: fire_path` parameter",
                ));
            }
        };
        let under = into.split('/').next().unwrap_or_default();
        if !LINK_ROOTS.contains(&under) || crate::subst::path_refusal(&into).is_some() {
            return Err(Finding::new(
                ActionCode::PathRefused,
                format!("{field}.into"),
                "a link is made only under `engines`, `envs` or `models`",
            ));
        }
        Ok(ActionBody::Link { model, into })
    }

    /// The container runtime a step uses: the first the profile reports in
    /// `os.container.installed` that Fire starts — `docker`, then `podman`, in the probe's order
    /// (D-F04-131). The action names its kind, never a path.
    fn runtime(&self, field: &str) -> Result<ContainerRuntime, Finding> {
        let installed = INSTALLED_RUNTIMES
            .parse::<FactPath>()
            .ok()
            .and_then(|path| self.sources.facts.fact(&path));
        let words: Vec<String> = match installed {
            Some(fire_kb::FactValue::List(found)) => found
                .iter()
                .filter_map(|word| word.text().map(str::to_owned))
                .collect(),
            _ => Vec::new(),
        };
        words
            .iter()
            .find_map(|word| match word.as_str() {
                "docker" => Some(ContainerRuntime::Docker),
                "podman" => Some(ContainerRuntime::Podman),
                _ => None,
            })
            .ok_or_else(|| {
                Finding::new(
                    ActionCode::StepKindNotBuilt,
                    field,
                    "the machine has no container runtime Fire starts (`docker`, `podman`)",
                )
            })
    }

    /// A `container`: the pinned image run once, every value resolved as a `run` step's are
    /// (D-F04-13, D-F04-131). A port is a number on the loopback address; a folder is one of
    /// Fire's, mounted at an absolute path of the container's that holds nothing a runtime
    /// would read as another option.
    fn container(
        &self,
        step: &fire_types::recipe::ContainerStep,
        field: &str,
    ) -> Result<ActionBody, Finding> {
        let image = self.pin(&step.image, &format!("{field}.image"))?;
        if image.image.is_none() {
            return Err(Finding::invalid(
                format!("{field}.image"),
                format!("the pin `{}` is not a container image", image.id),
            ));
        }
        let mut ports = Vec::new();
        for (position, port) in step.run.ports.iter().enumerate() {
            match port.host {
                fire_types::recipe::HostPort::Number(host) => ports.push(PublishedPort {
                    host,
                    container: port.container,
                }),
                fire_types::recipe::HostPort::Param(_) => {
                    return Err(Finding::invalid(
                        format!("{field}.run.ports.{position}.host"),
                        "a container a step runs publishes a port by its number",
                    ));
                }
            }
        }
        let mut volumes = Vec::new();
        for (position, volume) in step.run.volumes.iter().enumerate() {
            let at = format!("{field}.run.volumes.{position}");
            let target = &volume.target;
            if !target.starts_with('/')
                || target.contains([':', ',', '\\'])
                || target.contains("..")
            {
                return Err(Finding::new(
                    ActionCode::PathRefused,
                    format!("{at}.target"),
                    "a folder is mounted at an absolute path of the container's, with no `:`, \
                     `,`, `\\` or `..` in it",
                ));
            }
            volumes.push(ContainerMount {
                source: self.scope.path(&volume.source, &format!("{at}.source"))?,
                target: target.clone(),
                read_only: volume.read_only.unwrap_or(false),
            });
        }
        Ok(ActionBody::Container {
            runtime: self.runtime(field)?,
            image,
            args: self
                .scope
                .argv(&step.run.args, Place::Run, &format!("{field}.run.args"))?,
            env: self
                .scope
                .env(&step.run.env, Place::Run, &format!("{field}.run.env"))?,
            ports,
            volumes,
            devices: step.run.devices.clone(),
            gpus: step.run.gpus == Some(ContainerGpus::All),
            // Not stated is removed: a container is kept only when the recipe says so.
            remove: step.run.remove != Some(false),
            expect: step.expect.clone(),
        })
    }

    /// One step with every field concrete.
    fn body(&self, step: &RecipeStep, field: &str) -> Result<ActionBody, Finding> {
        let not_built = || {
            Err(Finding::new(
                ActionCode::StepKindNotBuilt,
                field,
                format!(
                    "a `{}` step is not carried out by this build",
                    crate::finding::word(&step.kind())
                ),
            ))
        };
        match step {
            RecipeStep::Fetch(step) => {
                let pin = self.pin(&step.artifact, &format!("{field}.artifact"))?;
                // An image is pulled into the runtime's store, by its digest (D-F04-131).
                if pin.image.is_some() {
                    return Ok(ActionBody::PullImage {
                        runtime: self.runtime(field)?,
                        pin,
                    });
                }
                Ok(ActionBody::Fetch { pin })
            }
            RecipeStep::Container(step) => self.container(step, field),
            RecipeStep::Unpack(step) => Ok(ActionBody::Unpack {
                pin: self.pin(&step.artifact, &format!("{field}.artifact"))?,
                also: step
                    .also
                    .iter()
                    .enumerate()
                    .map(|(position, also)| {
                        self.pin(also, &format!("{field}.also.{position}"))
                            .map(|pin| *pin)
                    })
                    .collect::<Result<_, _>>()?,
                also_into: self.also_into(step, &format!("{field}.also_into"))?,
                over: step
                    .over
                    .iter()
                    .enumerate()
                    .map(|(position, over)| {
                        self.pin(over, &format!("{field}.over.{position}"))
                            .map(|pin| *pin)
                    })
                    .collect::<Result<_, _>>()?,
                drop_top_folder: step.drop_top_folder.is_some(),
                dest: self.scope.path(&step.dest, &format!("{field}.dest"))?,
            }),
            RecipeStep::Run(step) => Ok(ActionBody::Run {
                bin: self.scope.path(&step.bin, &format!("{field}.bin"))?,
                args: self
                    .scope
                    .argv(&step.args, Place::Run, &format!("{field}.args"))?,
                env: self
                    .scope
                    .env(&step.env, Place::Run, &format!("{field}.env"))?,
                timeout_s: step.timeout_s,
                expect: step.expect.clone(),
                keep_as: self.kept(step.keep_as.as_ref(), field)?,
            }),
            RecipeStep::WriteFile(step) => self.write_file(step, field),
            RecipeStep::Service(step) => {
                let definition = self.definition(&step.service, &format!("{field}.service"))?;
                let spec = match step.op {
                    ServiceOp::Register => Some(Box::new(self.spec(&definition, field)?)),
                    _ => None,
                };
                Ok(ActionBody::Service {
                    op: step.op,
                    definition: step.service.clone(),
                    slot: self.slot(field)?,
                    spec,
                })
            }
            RecipeStep::Probe(step) => Ok(ActionBody::Probe {
                facet: step.facet,
                expect: step.expect.clone(),
            }),
            RecipeStep::HttpCheck(step) => Ok(ActionBody::HttpCheck {
                definition: step.service.clone(),
                slot: self.slot(field)?,
                request: step.request.clone(),
                expect: self.expect(&step.expect, &format!("{field}.expect"))?,
            }),
            RecipeStep::Benchmark(step) => Ok(ActionBody::Benchmark {
                definition: step.service.clone(),
                slot: self.slot(field)?,
                profile: step.profile.clone(),
                expect: step.expect.clone(),
            }),
            RecipeStep::Wait(step) => Ok(ActionBody::Wait {
                until: step.until.clone(),
                timeout_s: step.timeout_s,
            }),
            RecipeStep::Pkg(_)
            | RecipeStep::Installer(_)
            | RecipeStep::OsSetting(_)
            | RecipeStep::Reboot(_) => elevated_body(step, self.release, &self.scope, field),
            RecipeStep::Link(step) => self.link(step, field),
            RecipeStep::PyEnv(step) => self.py_env(step, field),
            RecipeStep::Ask(_) => not_built(),
        }
    }
}

/// Where a `link` may be made: the folders a recipe places files in (D-F04-85, `KR-44`).
const LINK_ROOTS: [&str; 3] = ["engines", "envs", "models"];

/// Why a `pkg` step that states `repo` is never carried out (D-F04-141): the knowledge base
/// withdrew it (its D-K04-3), and its validator refuses such a recipe before it is signed.
pub(crate) const REPO_WITHDRAWN: &str = "`repo` is withdrawn by the knowledge base (`C02_PKG_REPO`): \
                                         a repository's index cannot be pinned by size and hash, \
                                         so a package from one is not carried out";

/// The installer formats an `installer` step carries out (D-F04-82).
const INSTALLER_FORMATS: [&str; 5] = ["exe", "msi", "pkg", "deb", "rpm"];

/// One step of a kind that changes the machine for every user — or that waits for it to
/// restart — with every field concrete (D-F04-81 … D-F04-84). It reads nothing but the step,
/// the release's pins and the values in `scope`, so the helper can make the same action from
/// the same values ([`resolve_step`]).
fn elevated_body(
    step: &RecipeStep,
    release: &Release,
    scope: &Scope<'_>,
    field: &str,
) -> Result<ActionBody, Finding> {
    let not_built = |what: &str| {
        Err(Finding::new(
            ActionCode::StepKindNotBuilt,
            field,
            format!("{what} is not carried out by this build"),
        ))
    };
    match step {
        RecipeStep::Pkg(step) => {
            if step.repo.is_some() {
                return Err(Finding::new(
                    ActionCode::StepKindNotBuilt,
                    field,
                    REPO_WITHDRAWN,
                ));
            }
            if step.manager == PkgManager::Pacman {
                return not_built("a package through a manager that cannot hold a pinned version");
            }
            Ok(ActionBody::Pkg {
                manager: step.manager,
                packages: step.packages.clone(),
            })
        }
        RecipeStep::Installer(step) => {
            let pin = crate::class::pin(release, &step.artifact).ok_or_else(|| {
                Finding::invalid(
                    format!("{field}.artifact"),
                    format!("`{}` is not a pin of the release", step.artifact),
                )
            })?;
            if !pin
                .format
                .as_deref()
                .is_some_and(|format| INSTALLER_FORMATS.contains(&format))
            {
                return not_built("an installer of this format");
            }
            let mut args = Vec::new();
            for value in scope.argv(&step.args, Place::Run, &format!("{field}.args"))? {
                match value {
                    ResolvedValue::Text(text) => args.push(text),
                    _ => {
                        return Err(Finding::new(
                            ActionCode::PathRefused,
                            format!("{field}.args"),
                            "an installer is given text arguments only, never a path into a \
                             person's state root",
                        ));
                    }
                }
            }
            Ok(ActionBody::Installer {
                pin: Box::new(pin.clone()),
                args,
                exit_codes: step.exit_codes.clone(),
            })
        }
        RecipeStep::OsSetting(step) => {
            if step.setting == OsSetting::BootParam {
                return not_built("a kernel parameter");
            }
            Ok(ActionBody::OsSetting {
                setting: step.setting,
                key: step.key.clone(),
                value: step.value.clone(),
                hive: step.hive,
            })
        }
        RecipeStep::Reboot(step) => Ok(ActionBody::Reboot {
            reason: step.reason.clone(),
            until: step.until,
        }),
        _ => not_built("this kind of step"),
    }
}

/// The step `id` of `phase` in `variant` of `recipe`, when there is one.
pub fn find_step<'a>(
    recipe: &'a Recipe,
    variant: &str,
    phase: StepPhase,
    id: &str,
) -> Option<&'a RecipeStep> {
    let variant = recipe.variants.iter().find(|found| found.id == variant)?;
    phase_of(variant, phase).iter().find(|step| step.id() == id)
}

/// The steps of one phase of a variant: its `steps`, its `verify`, or its own `rollback` steps
/// (none when it declares `auto`).
fn phase_of(variant: &fire_types::recipe::RecipeVariant, phase: StepPhase) -> &[RecipeStep] {
    match phase {
        StepPhase::Steps => &variant.steps,
        StepPhase::Verify => &variant.verify,
        StepPhase::Rollback => match &variant.rollback {
            Rollback::Steps(steps) => steps,
            Rollback::Auto => &[],
        },
    }
}

/// One step of a checked recipe made into its action from values given, not from the facts:
/// what the helper does to check that the action it is asked for is a step of a signed recipe
/// with values that recipe allows (D-F04-75, check 7; D-F04-94). `n` is the action's position
/// in the approved list.
///
/// Only the kinds the helper carries out are made here — `pkg`, `installer`, `os_setting` and
/// `reboot` — because they read nothing of the machine, the store or the supervisor; for those
/// the action is the same one [`resolve`] makes from the same values, and so is its digest.
pub fn resolve_step(
    recipe: &Recipe,
    variant: &str,
    phase: StepPhase,
    id: &str,
    bindings: &[Binding],
    release: &Release,
    n: u32,
) -> Result<Action, Finding> {
    if let Some(finding) = check(recipe, release).into_iter().next() {
        return Err(finding);
    }
    let field = format!("variants.{variant}.{}.{id}", crate::finding::word(&phase));
    let step = find_step(recipe, variant, phase, id)
        .ok_or_else(|| Finding::invalid(&field, "the recipe has no such step"))?;
    let scope = Scope {
        recipe,
        bindings,
        pin: PinFields::of(release, &recipe.subject),
    };
    let body = elevated_body(step, release, &scope, &field)?;
    let safety = step_class(step, &recipe.subject, release)?;
    let position = recipe
        .variants
        .iter()
        .find(|found| found.id == variant)
        .and_then(|found| {
            phase_of(found, phase)
                .iter()
                .position(|found| found.id() == id)
        })
        .unwrap_or_default();
    Ok(Action::resolved_by_fire_recipe(ActionParts {
        n,
        step: StepRef {
            recipe: recipe.id.clone(),
            variant: Some(variant.to_owned()),
            n: u32::try_from(position)
                .unwrap_or(u32::MAX)
                .saturating_add(1),
            kind: step.kind(),
            id: Some(id.to_owned()),
            phase: Some(phase),
        },
        safety,
        consent: Vec::new(),
        undo: undo_of(step, &body),
        note: step.note().map(str::to_owned),
        body,
    }))
}

/// The configuration path the subject's article declares under `id` for this system, as the
/// article spells it.
fn config_path(release: &Release, subject: &KbRef, id: &str, facts: &dyn Facts) -> Option<String> {
    let family = "os.family"
        .parse::<FactPath>()
        .ok()
        .and_then(|path| facts.fact(&path))?;
    let family = family.text()?;
    let text = |entry: &serde_json::Value, name: &str| {
        entry
            .get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    release
        .article(subject.as_str())?
        .meta
        .field("config_paths")?
        .as_array()?
        .iter()
        .find(|entry| {
            text(entry, "id").as_deref() == Some(id) && text(entry, "os").as_deref() == Some(family)
        })
        .and_then(|entry| text(entry, "path"))
}

/// How an action is undone: the table of D-F04-17.
// One arm per reason an action is undone as it is, so two arms may give the same answer.
#[allow(clippy::match_same_arms)]
fn undo_of(step: &RecipeStep, body: &ActionBody) -> UndoKind {
    if step.irreversible() == Some(true) {
        return UndoKind::Irreversible;
    }
    match body {
        ActionBody::Fetch { .. }
        | ActionBody::Unpack { .. }
        | ActionBody::WriteFile { .. }
        | ActionBody::PyEnv { .. } => UndoKind::Auto,
        ActionBody::StoreModel { .. } => UndoKind::Kept,
        // A build's folder is removed, and never a stored file of it (D-F04-175).
        ActionBody::StoreModelFolder { .. } => UndoKind::Auto,
        ActionBody::Service { op, .. } => match op {
            ServiceOp::Register | ServiceOp::Start | ServiceOp::Restart => UndoKind::Auto,
            ServiceOp::Stop | ServiceOp::Unregister => UndoKind::None,
        },
        // A package the helper installed is removed through its ledger; a setting is put back
        // (D-F04-81, D-F04-83); a link is removed, and never what it names (D-F04-130).
        ActionBody::Pkg { .. }
        | ActionBody::OsSetting { .. }
        | ActionBody::Link { .. }
        | ActionBody::Firewall { .. } => UndoKind::Auto,
        // An installer that is a package file is undone as a package; any other has no
        // inverse Fire derives until its variant's own steps are carried out (D-F04-82,
        // D-F04-88), and the review says so before consent.
        ActionBody::Installer { pin, .. } => {
            if matches!(pin.format.as_deref(), Some("deb" | "rpm")) {
                UndoKind::Auto
            } else {
                UndoKind::Irreversible
            }
        }
        // An image pulled into a runtime's store is removed again when it was not there before;
        // a container that is kept is removed; one that is removed when it ends leaves nothing
        // (D-F04-131).
        ActionBody::PullImage { .. } => UndoKind::Auto,
        ActionBody::Container { remove, .. } => {
            if *remove {
                UndoKind::None
            } else {
                UndoKind::Auto
            }
        }
        // A restart is not undone; the resume hook it sets is the run's own (D-F04-84).
        ActionBody::Reboot { .. }
        | ActionBody::Run { .. }
        | ActionBody::Probe { .. }
        | ActionBody::HttpCheck { .. }
        | ActionBody::Benchmark { .. }
        | ActionBody::Wait { .. } => UndoKind::None,
    }
}

/// Turns the selected variant of `recipe` into actions whose every field is concrete.
///
/// Before one action is made: the recipe passes Fire's own check; a variant was selected; the
/// facts the plan was computed for reach the engine (D-F04-15); and every parameter resolves
/// (D-F04-12). Anything less is a [`Refused`] with every reason, and no action. `first` is the
/// position of the first action in the plan's list, from 1.
///
/// What is never in an action: a port's number, a per-start secret, an instance's id, where
/// the state root is, where the store keeps a file. So the digest of the list is the same
/// before a run, when it resumes, and on any state root (D-F04-20, D-F04-45).
// The checks before the first action, then the actions, in one place: a reviewer reads the
// order in which a recipe is refused from one function.
#[allow(clippy::too_many_lines)]
pub fn resolve(
    recipe: &Recipe,
    selection: &Selection<'_>,
    sources: &Sources<'_>,
    release: &Release,
    first: u32,
) -> Result<Resolved, Refused> {
    let findings = check(recipe, release);
    if !findings.is_empty() {
        return Err(Refused {
            unresolved: Vec::new(),
            findings,
        });
    }
    let variant = match selection.variant() {
        Some(variant) if selection.recipe() == &recipe.id => variant,
        _ => {
            return Err(Refused::of(Finding::new(
                selection.code().unwrap_or(ActionCode::VariantNone),
                "variants",
                "no variant of this recipe is selected",
            )));
        }
    };
    let findings = plan_facts_applied(
        recipe,
        variant,
        release,
        &sources.serve.unwrap_or(NOT_STATED),
    );
    if !findings.is_empty() {
        return Err(Refused {
            unresolved: Vec::new(),
            findings,
        });
    }
    // A parameter the selected variant does not use is not refused for want of a value
    // (D-F04-154): a recipe that declares a speech model's codec, or the context of a text
    // model, beside parameters of other variants still serves the variant that reads neither.
    let used = crate::params::used_by(recipe, variant, release);
    let bindings = bind(recipe, sources, release, used.as_ref())?;
    let builder = Builder {
        recipe,
        variant,
        release,
        sources,
        backend: variant.backend,
        scope: Scope {
            recipe,
            bindings: &bindings,
            pin: PinFields::of(release, &recipe.subject),
        },
    };
    let mut actions = Vec::new();
    let mut refused = Refused::default();
    // A variant's own `rollback` steps last, so the list and its digest hold them (D-F04-132).
    for phase in [StepPhase::Steps, StepPhase::Verify, StepPhase::Rollback] {
        let list = crate::finding::word(&phase);
        for (position, step) in phase_of(variant, phase).iter().enumerate() {
            let field = format!("variants.{}.{list}.{}", variant.id, step.id());
            let made = builder.body(step, &field).and_then(|body| {
                let safety = step_class(step, &recipe.subject, release)?;
                Ok((body, safety))
            });
            let (body, safety) = match made {
                Ok(made) => made,
                Err(finding) => {
                    refused.findings.push(finding);
                    continue;
                }
            };
            let consent = match &body {
                ActionBody::Fetch { pin } | ActionBody::PullImage { pin, .. } => {
                    download_facts(pin, release, sources.facts).flags
                }
                _ => Vec::new(),
            };
            let n = u32::try_from(actions.len())
                .ok()
                .and_then(|done| first.checked_add(done));
            let (Some(n), Ok(at)) = (n, u32::try_from(position)) else {
                refused
                    .findings
                    .push(Finding::invalid(field, "the plan holds too many actions"));
                continue;
            };
            actions.push(Action::resolved_by_fire_recipe(ActionParts {
                n,
                step: StepRef {
                    recipe: recipe.id.clone(),
                    variant: Some(variant.id.clone()),
                    n: at.saturating_add(1),
                    kind: step.kind(),
                    id: Some(step.id().to_owned()),
                    phase: Some(phase),
                },
                safety,
                consent,
                undo: undo_of(step, &body),
                note: step.note().map(str::to_owned),
                body,
            }));
        }
    }
    if !refused.is_empty() {
        return Err(refused);
    }
    Ok(Resolved {
        variant: variant.id.clone(),
        bindings,
        actions,
    })
}

/// The built-in `store/model` action: the model file the plan names for `slot`, fetched into
/// the store exactly as a `fetch` step fetches (D-F04-38). `n` is its position in the plan's
/// list, from 1.
///
/// Its undo is `kept`: a default undo does not remove a verified model (D-F04-26). So the pin
/// must be a model file: any other artifact fetched through here would be kept by an undo that
/// is meant to remove it, and is refused.
pub fn store_model(
    slot: &str,
    artifact: &KbRef,
    release: &Release,
    facts: &dyn Facts,
    n: u32,
) -> Result<Action, Finding> {
    store_model_found(slot, artifact, release, facts, n, None)
}

/// [`store_model`], adopting the pin from the file found on this machine that `found` names in
/// place of the download, when it names one (spec F05, D-F05-46): the action asks no consent a
/// download asks for its size or the network, and its review row says `found`.
pub fn store_model_found(
    slot: &str,
    artifact: &KbRef,
    release: &Release,
    facts: &dyn Facts,
    n: u32,
    found: Option<fire_types::FoundSource>,
) -> Result<Action, Finding> {
    let field = BuiltinAction::StoreModel.as_str();
    let pin = release
        .artifact(artifact.as_str())
        .map(|entry| &entry.pin)
        .ok_or_else(|| {
            Finding::invalid(field, format!("`{artifact}` is not a pin of the release"))
        })?;
    if pin.kind != PinKind::ModelFile {
        return Err(Finding::invalid(
            field,
            format!("the pin `{artifact}` is not a model file"),
        ));
    }
    if pin.urls.is_empty() {
        return Err(Finding::new(
            ActionCode::StepKindNotBuilt,
            field,
            format!("the pin `{artifact}` is not a download"),
        ));
    }
    Ok(Action::resolved_by_fire_recipe(ActionParts {
        n,
        step: StepRef {
            recipe: KbRef::from(field),
            variant: None,
            n: 1,
            kind: StepKind::Fetch,
            id: None,
            phase: None,
        },
        safety: SafetyClass::S1,
        // A file found on this machine is no download: it asks no consent a download asks for
        // its size or the network (spec F05, D-F05-45).
        consent: match &found {
            Some(found) => crate::class::found_facts(download_facts(pin, release, facts), found),
            None => download_facts(pin, release, facts),
        }
        .flags,
        undo: UndoKind::Kept,
        note: None,
        body: ActionBody::StoreModel {
            slot: slot.to_owned(),
            pin: Box::new(pin.clone()),
            found,
        },
    }))
}

/// The built-in `store/model_folder` action (D-F04-175): the folder of the build the plan
/// names for `slot`, laid out in the store from the files the `store/model` actions before it
/// fetched. `artifact` is the build's main pin, `files` every file of its folder as the
/// catalog joined it, and `n` its position in the plan's list, from 1.
///
/// Class S1. It downloads nothing, so it asks for no consent; its undo removes the folder and
/// never a stored file — each of those is kept, or removed, by its own `store/model` record.
///
/// Every file is held to the release once more: its path to the form of a build's folder
/// (spec F05, D-F05-34), its pin to a model file of this release with the size and the digest
/// the action states. So the list a person approves is the release's, whoever joined it.
pub fn store_model_folder(
    slot: &str,
    model: &KbRef,
    artifact: &KbRef,
    files: &[CatalogFolderFile],
    release: &Release,
    n: u32,
) -> Result<Action, Finding> {
    let field = BuiltinAction::StoreModelFolder.as_str();
    if files.is_empty() {
        return Err(Finding::new(
            ActionCode::ParamUnresolved,
            field,
            format!("the build `{artifact}` is one file: it states no folder"),
        ));
    }
    let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    if let Some(why) = fire_types::recipe::build_folder_refusal(&paths) {
        return Err(Finding::new(ActionCode::PathRefused, field, why));
    }
    // The build's own file, exactly once (spec F01 §7.2, `KR-FREQ-8`).
    let mut own = files.iter().filter(|file| &file.artifact == artifact);
    if own.next().is_none() || own.next().is_some() {
        return Err(Finding::invalid(
            field,
            format!("the folder of `{artifact}` does not hold the build's own file exactly once"),
        ));
    }
    for file in files {
        let pin = release
            .artifact(file.artifact.as_str())
            .map(|entry| &entry.pin)
            .ok_or_else(|| {
                Finding::invalid(
                    field,
                    format!("`{}` is not a pin of the release", file.artifact),
                )
            })?;
        if pin.kind != PinKind::ModelFile {
            return Err(Finding::invalid(
                field,
                format!("the pin `{}` is not a model file", file.artifact),
            ));
        }
        if pin.bytes != file.bytes || pin.sha256 != file.sha256 {
            return Err(Finding::invalid(
                field,
                format!(
                    "`{}` is not stated with the size and the digest of its pin `{}`",
                    file.path, file.artifact
                ),
            ));
        }
    }
    // In the paths' order, whatever order the catalog listed them in: one build is one
    // action, and one digest of the list.
    let mut files = files.to_vec();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Action::resolved_by_fire_recipe(ActionParts {
        n,
        step: StepRef {
            recipe: KbRef::from(field),
            variant: None,
            n: 1,
            kind: StepKind::Link,
            id: None,
            phase: None,
        },
        safety: SafetyClass::S1,
        consent: Vec::new(),
        undo: UndoKind::Auto,
        note: Some(format!(
            "The folder of {model}, laid out in the store from the {} files of its build; undo \
             removes the folder and keeps the files.",
            files.len()
        )),
        body: ActionBody::StoreModelFolder {
            slot: slot.to_owned(),
            model: model.clone(),
            artifact: artifact.clone(),
            files,
        },
    }))
}

/// The built-in `os/firewall` action (spec F10, D-F10-68, D-F10-69): a rule of the Windows
/// firewall that blocks every outgoing connection of `program` — the engine's program, relative
/// to the state root — added by `fire-helper`. Class S3; its undo record removes the rule
/// through the helper's ledger. `n` is its position in the plan's list, from 1. The helper
/// makes the same action from its request and compares the digests, so there is one reading.
pub fn firewall_rule(program: &str, n: u32) -> Action {
    Action::resolved_by_fire_recipe(ActionParts {
        n,
        step: StepRef {
            recipe: KbRef::from(BuiltinAction::Firewall.as_str()),
            variant: None,
            n: 1,
            kind: StepKind::OsSetting,
            id: None,
            phase: None,
        },
        safety: SafetyClass::S3,
        consent: Vec::new(),
        undo: UndoKind::Auto,
        note: Some(format!(
            "A rule of the system's firewall that keeps {program} off the network; undo removes it."
        )),
        body: ActionBody::Firewall {
            program: program.to_owned(),
        },
    })
}

/// What a person is shown of each action before consent.
///
/// Every row is derived from the action it describes: its position, step, kind, class,
/// consent, undo and note are the action's own, and a download's row is
/// [`download_facts`] of the action's own pin — the one reading of a pin, which is where the
/// "not known" notes of D-F04-7 come from. The release and the facts are read for those notes
/// and for nothing else; the recipe is not read at all.
pub fn preview(actions: &[Action], release: &Release, facts: &dyn Facts) -> Vec<ActionPreview> {
    // The system the plan is for: what each started program will be confined by there.
    let system = family_of(facts);
    let confined = |launched, network, rule_planned| {
        system.map(|system| fire_types::confine::expected(system, launched, network, rule_planned))
    };
    actions
        .iter()
        .map(|action| {
            let body = action.body();
            let mut downloads = Vec::new();
            let mut writes = Vec::new();
            let mut launches = None;
            let mut service = None;
            match body {
                // A model adopted from a file found on this machine is shown as such, with no
                // download's consent (spec F05, D-F05-46).
                ActionBody::StoreModel {
                    pin,
                    found: Some(found),
                    ..
                } => {
                    downloads.push(crate::class::found_facts(
                        download_facts(pin, release, facts),
                        found,
                    ));
                }
                ActionBody::Fetch { pin }
                | ActionBody::StoreModel { pin, .. }
                | ActionBody::PullImage { pin, .. } => {
                    downloads.push(download_facts(pin, release, facts));
                }
                // What a container may write of Fire's: the folders it is given to write in.
                ActionBody::Container { volumes, .. } => writes.extend(
                    volumes
                        .iter()
                        .filter(|volume| !volume.read_only)
                        .map(|volume| volume.source.clone()),
                ),
                ActionBody::Unpack { dest, .. } | ActionBody::PyEnv { dest, .. } => {
                    writes.push(dest.clone());
                }
                ActionBody::Link { into, .. } => writes.push(into.clone()),
                // The folder's place is the store's to name, from the list of its files; what
                // a person reads is that the store is written to.
                ActionBody::StoreModelFolder { .. } => writes.push("store/folders".to_owned()),
                ActionBody::WriteFile { dest, .. } => writes.push(match dest {
                    WriteTarget::StateRoot(path) | WriteTarget::Config { path, .. } => path.clone(),
                }),
                ActionBody::Run { bin, args, env, .. } => {
                    launches = Some(LaunchPreview {
                        bin: bin.clone(),
                        args: args.clone(),
                        env: env.keys().cloned().collect(),
                        device: None,
                        confinement: confined(Launched::Step, None, false),
                    });
                }
                ActionBody::Service {
                    op,
                    definition,
                    slot,
                    ..
                } => {
                    service = Some(definition.clone());
                    if matches!(op, ServiceOp::Start | ServiceOp::Restart) {
                        launches =
                            registered(actions, definition, slot).map(|spec| LaunchPreview {
                                bin: spec.exec.bin.clone(),
                                args: spec.exec.args.clone(),
                                env: spec.exec.env.keys().cloned().collect(),
                                device: spec.device.clone(),
                                confinement: confined(
                                    Launched::Engine,
                                    spec.network,
                                    plans_rule(actions, &spec.exec.bin),
                                ),
                            });
                    }
                }
                ActionBody::HttpCheck { definition, .. }
                | ActionBody::Benchmark { definition, .. } => service = Some(definition.clone()),
                ActionBody::Probe { .. }
                | ActionBody::Wait { .. }
                | ActionBody::Pkg { .. }
                | ActionBody::Installer { .. }
                | ActionBody::OsSetting { .. }
                | ActionBody::Firewall { .. }
                | ActionBody::Reboot { .. } => {}
            }
            ActionPreview {
                n: action.n(),
                step: action.step().clone(),
                kind: body.kind(),
                safety: action.safety(),
                consent: action.consent().to_vec(),
                undo: action.undo(),
                downloads,
                writes,
                launches,
                service,
                note: action.note().map(str::to_owned),
            }
        })
        .collect()
}

/// Whether the list adds the firewall rule for the program at `program` (D-F10-69).
fn plans_rule(actions: &[Action], program: &str) -> bool {
    actions.iter().any(|action| {
        matches!(action.body(), ActionBody::Firewall { program: ruled } if ruled == program)
    })
}

/// The operating-system family the facts are of. `None`: they do not say.
fn family_of(facts: &dyn Facts) -> Option<fire_types::profile::OsFamily> {
    use fire_types::profile::OsFamily;
    let family = "os.family"
        .parse::<FactPath>()
        .ok()
        .and_then(|path| facts.fact(&path))?;
    Some(match family.text()? {
        "windows" => OsFamily::Windows,
        "linux" => OsFamily::Linux,
        "macos" => OsFamily::Macos,
        _ => OsFamily::Other,
    })
}

/// What the list registers for a definition and a slot: the program a later start launches.
fn registered<'a>(
    actions: &'a [Action],
    wanted: &KbRef,
    for_slot: &str,
) -> Option<&'a ServiceSpec> {
    actions.iter().find_map(|action| match action.body() {
        ActionBody::Service {
            definition,
            slot,
            spec: Some(spec),
            ..
        } if definition == wanted && slot == for_slot => Some(spec.as_ref()),
        _ => None,
    })
}

/// The canonical JSON of an action list: the keys of every object sorted, no space between
/// tokens, every number and string exactly as this build writes it.
///
/// It is the text the digest is taken over. A number of a predicate is held as floating
/// point, so a recipe's `2` is written `2.0` here; the digest is taken over this text on both
/// sides of the comparison, never over the recipe's own bytes (D-F04-44).
pub fn canonical(actions: &[Action]) -> String {
    let mut out = String::new();
    // An action is plain data, so this cannot fail; and if it ever did, an empty list's text
    // would not be the answer: the text then names what failed, and matches no approved digest.
    match serde_json::to_value(actions) {
        Ok(value) => write_canonical(&value, &mut out),
        Err(error) => out.push_str(&error.to_string()),
    }
    out
}

fn write_canonical(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::Object(fields) => {
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort();
            out.push('{');
            for (position, key) in keys.into_iter().enumerate() {
                if position > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::Value::from(key.as_str()).to_string());
                out.push(':');
                write_canonical(&fields[key], out);
            }
            out.push('}');
        }
        serde_json::Value::Array(items) => {
            out.push('[');
            for (position, item) in items.iter().enumerate() {
                if position > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

/// The digest of a plan's alternates (D-F04-133): the SHA-256 of the canonical JSON of what each
/// one is — its recipe, its step, its alternative, its variant and the digest of its own list —
/// in the plan's order. What a person was shown of each is not in it: the digest of its list
/// stands for its actions, and a preview is derived from them.
pub fn alternates_digest(alternates: &[fire_types::Alternate]) -> Sha256Hex {
    let written: Vec<serde_json::Value> = alternates
        .iter()
        .map(|alternate| {
            serde_json::json!({
                "recipe": alternate.recipe,
                "step": alternate.step,
                "alt": alternate.alt,
                "variant": alternate.variant,
                "actions_sha256": alternate.actions_sha256,
            })
        })
        .collect();
    let mut text = String::new();
    write_canonical(&serde_json::Value::Array(written), &mut text);
    match fire_kb::verify::sha256_hex(text.as_bytes()).parse() {
        Ok(digest) => digest,
        Err(_) => unreachable!("a SHA-256 is 64 lower-case hexadecimal characters"),
    }
}

/// The SHA-256 of [`canonical`]: what a plan records as `actions_sha256` when its review is
/// written, and what the executor compares before the first action and whenever a run is
/// resumed (D-F04-20).
pub fn digest(actions: &[Action]) -> Sha256Hex {
    let hex = fire_kb::verify::sha256_hex(canonical(actions).as_bytes());
    match hex.parse() {
        Ok(digest) => digest,
        Err(_) => unreachable!("a SHA-256 is 64 lower-case hexadecimal characters"),
    }
}
