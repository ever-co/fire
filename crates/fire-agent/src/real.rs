// SPDX-License-Identifier: Apache-2.0
//! The run's ports over a verified release and a machine profile (spec F09).
//!
//! One wiring, used by the command and by the harness alike. A second copy of it in either place
//! would be two readings of the same release, and the first time they differed nobody would see
//! it until the binary and its tests disagreed.
//!
//! Everything here is a read of data that was verified when the knowledge base was synced, or
//! arithmetic over it: the release's indices, the class rules applied to the profile, stage one
//! of the knowledge base's own filter, the catalog and the disk plan. It reads frontmatter and
//! computed facts to decide what applies; article text is only ever handed on as an excerpt for a
//! brain to read.

use fire_brain::knowledge::compiled;
use fire_brain::{KnowledgeError, PromptTemplate, Snippet};
use fire_kb::{
    ChainedFacts, Context, Facts, Filter, JsonFacts, LexicalIndex, ProfileSummary, Release,
    RetrieveRequest, filter, guides_that_decide, profile_facts, retrieve, summarise,
};
use fire_recipe::{
    Capabilities, ModelSource, Sources, download_facts, firewall_rule, preview, read, resolve,
    select, store_model_folder, store_model_found,
};
use fire_types::action::{Action, ActionBody, Binding};
use fire_types::kb::{
    ArticleType, Backend, IntentsPolicy, ResidencyPolicy, Slot, ThresholdsPolicy,
};
use fire_types::recipe::{Recipe, ServiceOp};
use fire_types::service::NetworkUse;
use fire_types::{
    ActionCode, BackendStatus, BuiltinAction, Catalog, DiskPlan, GpuFacts, KbRef, MachineProfile,
    PlanDownload, PlanStep, RankRequest, Ranking, RunState, SafetyClass, ServeFacts, UndoKind,
};
use serde::Deserialize;
use serde_json::Value;

use crate::agent::Machine;
use crate::ports::{
    AfterFailure, Blocker, Chosen, EngineSteps, Knob, Knowledge, PinFacts, Planner,
    PreparedQuestion, PreparedReason, RetryChange, Serving, TuningSpace,
};
use crate::question::CardOption;
use crate::violation::ViolationCode;

/// What a first planning call is briefed with: the guides that decide these things, in this
/// order. The words are the knowledge base's own vocabulary for what a guide decides.
const BRIEFED_DECISIONS: [&str; 3] = ["model", "quant", "engine"];

/// The verbs of the recipes a setup plan lists, in the order the run's states carry them out
/// (spec F09, D-F09-44 and D-F09-50). Which verbs a kind of run includes belongs to the run,
/// not to any engine: a recipe is listed because its engine's article declares it, and for no
/// other reason.
const SETUP_VERBS: [&str; 6] = [
    "install",
    "configure",
    "serve",
    "benchmark",
    "tune",
    "verify",
];

/// The verbs of an engine's own recipes: run once, however many slots the engine serves. The
/// rest are run for one slot, after that slot's model is in the store.
const ENGINE_VERBS: [&str; 2] = ["install", "configure"];

/// The tokens an excerpt set may take in one call, which is F07's cap for the block.
const EXCERPT_TOKENS: u64 = 900;

/// A prepared question, as the release's prompts index carries it.
#[derive(Debug, Deserialize)]
struct QuestionEntry {
    id: String,
    text: String,
    options: Vec<OptionEntry>,
}

#[derive(Debug, Deserialize)]
struct OptionEntry {
    id: String,
    label: String,
}

/// A prepared reason, as the release's prompts index carries it.
#[derive(Debug, Deserialize)]
struct ReasonEntry {
    id: String,
    text: String,
}

/// A release and a machine, as a run reads them.
pub struct Site<'a> {
    release: &'a Release,
    profile: &'a MachineProfile,
    /// The profile as facts.
    probed: JsonFacts,
    /// What the release's class rules derive for it, when the release ships rules.
    summary: Option<ProfileSummary>,
    /// That summary as facts, for the conditions that read it.
    derived: JsonFacts,
    index: LexicalIndex,
    catalog: Catalog,
    /// The models nobody has run that a person took on this machine, each as the entry it is
    /// judged as (spec F06, D-F06-98). Ranked only where a request asks.
    untested: Catalog,
    thresholds: Option<ThresholdsPolicy>,
    /// What was measured on this machine, when it is this machine's (spec F06, D-F06-37).
    calibration: Option<fire_types::calibration::Calibration>,
    /// What this build carries out on the machine the plan is for, at the class granted
    /// (spec F09, D-F09-75): every selection the run makes uses it.
    build: Capabilities,
    /// The device a person pinned the plan to, by its stable id (spec F09, D-F09-110). `None`:
    /// the class rules' best device.
    device: Option<String>,
    /// Which file found on this machine a model's pin is, by what the store remembers (spec
    /// F05, D-F05-46). `None`: nothing found is offered, and every model is downloaded.
    found: Option<FoundLookup<'a>>,
}

/// Which file found on this machine a pin is, if any (spec F05, D-F05-46).
pub type FoundLookup<'a> =
    &'a dyn Fn(&fire_types::kb::ArtifactPin) -> Option<fire_types::FoundSource>;

impl<'a> Site<'a> {
    /// Reads a release for one machine.
    pub fn new(release: &'a Release, profile: &'a MachineProfile) -> Self {
        let probed = profile_facts(profile);
        let curated = fire_store::catalog(release.models(), release.artifacts());
        // The card table's figure is laid over the rules' answer (spec F03, D-F03-49), so that
        // a recipe's condition and the estimate read the same summary.
        let summary = release.class_rules().map(|rules| {
            let mut summary = summarise(rules, &probed);
            fire_kb::rate_best_device(&mut summary, &release.classes().cards, &probed);
            summary
        });
        let derived = summary.as_ref().map_or_else(
            || JsonFacts::new(Value::Object(serde_json::Map::new())),
            ProfileSummary::as_facts,
        );
        Self {
            release,
            profile,
            probed,
            derived,
            summary,
            // Built in memory: the cache under the state root is the knowledge-base client's to
            // write, and a run writes nothing but its own files.
            index: LexicalIndex::build(release),
            catalog: curated.clone(),
            untested: fire_store::untested_catalog(
                release.taken(),
                release.untested_pins(),
                &curated,
                release.articles(),
            ),
            thresholds: release
                .policy()
                .thresholds
                .as_ref()
                .and_then(|block| ThresholdsPolicy::from_open(block).ok()),
            calibration: None,
            build: Capabilities::m4(&word(&profile.os.family), false)
                .with_runtimes(&runtimes(profile)),
            device: None,
            found: None,
        }
    }

    /// The file found on this machine that the pin of `artifact` is, adopted in its place (spec
    /// F05, D-F05-46). `None`: none is, or nothing found is offered.
    fn adopted(&self, artifact: &KbRef) -> Option<fire_types::FoundSource> {
        let lookup = self.found?;
        lookup(&self.release.artifact(artifact.as_str())?.pin)
    }

    /// The same reading, offering a model's pin from a file found on this machine where `found`
    /// names one (spec F05, D-F05-46): the plan adopts it in place of the download, and asks no
    /// consent a download asks for its size or the network.
    #[must_use]
    pub fn finding(mut self, found: FoundLookup<'a>) -> Self {
        self.found = Some(found);
        self
    }

    /// The same reading, pinned to one device of the machine by its stable id instead of the
    /// one the class rules choose (spec F09, D-F09-110): the class, the memory a model may use,
    /// the ranking, the build a recipe selects and the card an engine is told to use are all
    /// worked out for it. `None` keeps the rules' choice. A device the machine does not have,
    /// or a card the rules do not count, is refused, and nothing is planned on another device
    /// in its place.
    pub fn on_device(mut self, device: Option<&str>) -> Result<Self, fire_kb::DeviceRefused> {
        let Some(device) = device else {
            return Ok(self);
        };
        let rules = self
            .release
            .class_rules()
            .ok_or(fire_kb::DeviceRefused::NoRules)?;
        let mut summary = fire_kb::summarise_on(rules, &self.probed, device)?;
        fire_kb::rate_best_device(&mut summary, &self.release.classes().cards, &self.probed);
        self.derived = summary.as_facts();
        self.summary = Some(summary);
        self.device = Some(device.to_owned());
        Ok(self)
    }

    /// The device the plan is pinned to, when a person pinned it (spec F09, D-F09-110).
    pub fn device(&self) -> Option<&str> {
        self.device.as_deref()
    }

    /// The ids a plan on this machine may be pinned to: its cards, then the processor (spec
    /// F09, D-F09-110).
    pub fn devices(&self) -> Vec<String> {
        self.release
            .class_rules()
            .map(|rules| fire_kb::devices(rules, &self.probed))
            .unwrap_or_default()
    }

    /// The same reading, planning at `granted` — the highest class the person allowed — with
    /// `helper` saying whether `fire-helper` (or its stand-in) is there to carry out an action
    /// that needs an administrator (spec F09, D-F09-75). Without it the grant is S2 and no
    /// helper is assumed.
    #[must_use]
    pub fn granting(mut self, granted: SafetyClass, helper: bool) -> Self {
        self.build = Capabilities::m4(&word(&self.profile.os.family), helper)
            .with_runtimes(&runtimes(self.profile))
            .with_max_class(granted);
        self
    }

    /// The class the plan is made at.
    pub const fn granted(&self) -> SafetyClass {
        self.build.max_class
    }

    /// The same reading, with what was measured on a machine: the estimator ranks with it
    /// only when it is the calibration of **this** machine — its fingerprint the profile's
    /// `profile_hash` (spec F06, D-F06-37; D-F06-40). Another machine's is not used, and
    /// none at all ranks as before, byte for byte.
    #[must_use]
    pub fn calibrated(mut self, calibration: Option<fire_types::calibration::Calibration>) -> Self {
        self.calibration = calibration.filter(|found| found.is_for(&self.profile.profile_hash));
        self
    }

    /// The release's thresholds policy, as this build reads it.
    pub const fn thresholds(&self) -> Option<&ThresholdsPolicy> {
        self.thresholds.as_ref()
    }

    /// The ids of the workloads the release defines, in its order (spec F09, D-F09-81): what a
    /// person may name. Empty for a release from before them, or one whose intents policy this
    /// build cannot read.
    pub fn workloads(&self) -> Vec<String> {
        self.release
            .policy()
            .intents
            .as_ref()
            .and_then(|block| IntentsPolicy::from_open(block).ok())
            .map(|policy| {
                policy
                    .workloads
                    .into_iter()
                    .map(|workload| workload.id)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// What the release's class rules derive for this machine.
    pub const fn summary(&self) -> Option<&ProfileSummary> {
        self.summary.as_ref()
    }

    /// The catalog of the release.
    pub const fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// The models nobody has run that a person took on this machine (spec F06, D-F06-98).
    pub const fn untested(&self) -> &Catalog {
        &self.untested
    }

    /// The machine as a run needs to know it. The summary text is built from named fields — the
    /// class, the tags, the usable memory, the device, the system — and never by copying the
    /// profile, so nothing that identifies the machine or its user can ride along.
    pub fn machine(&self) -> Machine {
        let mut lines: Vec<String> = Vec::new();
        let family = word(&self.profile.os.family);
        let arch = word(&self.profile.os.arch);
        lines.push(format!("os: {family} {arch}"));
        if let Some(summary) = &self.summary {
            if let Some(class) = &summary.hardware_class {
                lines.push(format!("hardware_class: {class}"));
            }
            if let Some(device) = &summary.best_device_id {
                lines.push(format!("best_device: {device}"));
            }
            if let Some(bytes) = summary.usable_model_memory_bytes {
                lines.push(format!("usable_model_memory_bytes: {bytes}"));
            }
            if !summary.tags.is_empty() {
                lines.push(format!("tags: {}", summary.tags.join(", ")));
            }
        }
        Machine {
            profile_hash: self.profile.profile_hash.clone(),
            hardware_class: self
                .summary
                .as_ref()
                .and_then(|summary| summary.hardware_class.clone()),
            summary: lines.join("\n"),
        }
    }

    /// Runs `read` over the machine's facts as a condition of the knowledge base sees them: what
    /// the class rules decided first, then the profile with the best device chosen.
    fn with_facts<R>(&self, read: impl FnOnce(&dyn Facts) -> R) -> R {
        let bound = self
            .summary
            .as_ref()
            .and_then(|summary| summary.best_device_id.as_deref())
            .and_then(|device| self.probed.with_device(device));
        let profile: &dyn Facts = bound.as_deref().unwrap_or(&self.probed);
        let chain = ChainedFacts::new(vec![&self.derived as &dyn Facts, profile]);
        read(&chain)
    }

    /// The articles that apply to this machine: stage one of the knowledge base's filter.
    fn applicable(&self, wanted: &Filter) -> Vec<String> {
        self.with_facts(|facts| filter(self.release, facts, wanted, &Context::default()).articles)
    }

    fn excerpts(&self, request: &RetrieveRequest) -> Vec<Snippet> {
        retrieve(self.release, &self.index, request)
            .snippets
            .into_iter()
            .map(snippet)
            .collect()
    }

    /// One recipe as a step of a plan with the actions it resolves to, or what stands in its
    /// way. The recipe is read, the variant is selected and the actions are resolved by the
    /// recipe engine: nothing about a variant is worked out here (spec F09, D-F09-44).
    fn recipe_step(
        &self,
        id: &str,
        serving: &Serving,
        facts: &dyn Facts,
        first: u32,
    ) -> Result<Stepped, Blocker> {
        let Some(entry) = self.release.recipe(id) else {
            return Err(refused(
                id,
                ActionCode::RecipeInvalid,
                "the engine's article declares the recipe and the release does not carry it",
            ));
        };
        let recipe = read(entry).map_err(|finding| refused(id, finding.code, &finding.detail))?;
        let selection = select(&recipe, self.release, facts, &self.build);
        if selection.variant().is_none() {
            let code = selection.code().unwrap_or(ActionCode::VariantNone);
            let mut detail = nothing_selected(&selection, code);
            // What a higher grant would select, from the same function as a plan's
            // `with_grant` (spec F09, D-F09-93).
            if let Some(offer) = self.with_grant(&recipe, facts, None) {
                detail = format!(
                    "{detail} A grant of {} selects `{}`.",
                    offer.class.as_str(),
                    offer.variant
                );
            }
            return Err(refused(id, code, &detail));
        }
        let sources = sources_for(serving, facts, &recipe.id, &self.catalog);
        let resolved = resolve(&recipe, &selection, &sources, self.release, first).map_err(
            |refusal| match (refusal.findings.first(), refusal.unresolved.first()) {
                (Some(finding), _) => refused(id, finding.code, &finding.detail),
                (None, Some(unresolved)) => refused(
                    id,
                    ActionCode::ParamUnresolved,
                    &format!(
                        "the parameter `{}` has no value ({})",
                        unresolved.name,
                        word(&unresolved.why)
                    ),
                ),
                (None, None) => refused(
                    id,
                    ActionCode::RecipeInvalid,
                    "the recipe could not be resolved",
                ),
            },
        )?;
        let mut step = plan_step(id, Some(resolved.variant), &resolved.actions);
        // Why no way without an administrator fits (spec F04, D-F04-140; F09 D-F09-79): the
        // sentence of the reason its step names, and that the recipe does not say when it
        // names none.
        let stated = selection
            .variant()
            .and_then(|chosen| self.why_elevated(&recipe, chosen));
        step.elevated_because = selection.elevated_because().map(|because| {
            format!(
                "{because}; {WHY_NO_OTHER_WAY}: {}",
                stated.as_deref().unwrap_or(RECIPE_DOES_NOT_SAY)
            )
        });
        step.with_grant = self.with_grant(&recipe, facts, step.variant.as_deref());
        // What a failed step may switch to without a new review, each in a list of its own
        // numbered from 1, and what may not, with why (spec F04, D-F04-133).
        let (alternates, unlisted) = selection.variant().map_or_else(Default::default, |chosen| {
            fire_recipe::switches(&recipe, chosen, &sources, self.release, &self.build, 1)
        });
        Ok(Stepped {
            step,
            actions: resolved.actions,
            bindings: resolved.bindings,
            alternates: alternates
                .into_iter()
                .map(|switch| fire_types::Alternate {
                    recipe: recipe.id.clone(),
                    actions: preview(&switch.actions, self.release, facts),
                    actions_sha256: fire_recipe::digest(&switch.actions),
                    step: switch.step,
                    alt: switch.alt,
                    variant: switch.variant,
                })
                .collect(),
            unlisted: unlisted
                .into_iter()
                .map(|left| {
                    format!(
                        "{id}: if `{}` fails, the alternative `{}` sends the run back to its \
                         review: {}",
                        left.step, left.alt, left.why
                    )
                })
                .collect(),
        })
    }

    /// The sentence of the first reason a step of `variant` that needs an administrator states
    /// in `why_elevated` (spec F04, D-F04-140), from the release's prepared reasons. `None`: no
    /// such step states one, or the release has no such reason.
    fn why_elevated(
        &self,
        recipe: &Recipe,
        variant: &fire_types::recipe::RecipeVariant,
    ) -> Option<String> {
        let id = variant
            .steps
            .iter()
            .chain(&variant.verify)
            .filter(|step| {
                fire_recipe::step_class(step, &recipe.subject, self.release)
                    .is_ok_and(|class| class >= SafetyClass::S3)
            })
            .find_map(|step| step.why_elevated())?;
        self.reasons()
            .into_iter()
            .find(|reason| reason.id == id.as_str())
            .map(|reason| reason.text)
    }

    /// The variant a grant above the one the plan is made at would select instead of
    /// `selected`, and the class it needs (spec F09, D-F09-79): the recipe selected again at
    /// S4. `None`: the plan is made at S4 already, or no grant changes the selection.
    fn with_grant(
        &self,
        recipe: &Recipe,
        facts: &dyn Facts,
        selected: Option<&str>,
    ) -> Option<fire_types::GrantOffer> {
        if self.build.max_class >= SafetyClass::S4 {
            return None;
        }
        let wider = self.build.clone().with_max_class(SafetyClass::S4);
        let other = select(recipe, self.release, facts, &wider);
        let variant = other.variant()?;
        let class = other.classified()?.safety;
        (Some(variant.id.as_str()) != selected && class > self.build.max_class).then(|| {
            fire_types::GrantOffer {
                class,
                variant: variant.id.clone(),
            }
        })
    }

    /// The steps and the actions of one choice, over `facts`: the machine's, with the plan's.
    /// The program of an engine `actions` register whose definition keeps it off the network
    /// (`network: none`), when this plan may add the firewall rule for it: the plan is for
    /// Windows, the grant reaches S3 and the helper is there (spec F10, D-F10-69).
    fn firewall_for(&self, actions: &[Action]) -> Option<String> {
        let allowed = self.build.system.as_deref() == Some("windows")
            && self.build.helper
            && self.build.max_class >= SafetyClass::S3;
        if !allowed {
            return None;
        }
        actions.iter().find_map(|action| match action.body() {
            ActionBody::Service {
                op: ServiceOp::Register,
                spec: Some(spec),
                ..
            } if spec.network == Some(NetworkUse::None) => Some(spec.exec.bin.clone()),
            _ => None,
        })
    }

    // An engine's recipes in the order a plan carries them, the model's store among them, in one
    // place: split, the order a reviewer checks would be spread over several functions.
    #[allow(clippy::too_many_lines)]
    fn listed(&self, serving: &Serving, facts: &dyn Facts) -> EngineSteps {
        let mut found = EngineSteps::default();
        // The recipes an engine has are the ones its own article declares.
        let declared: Vec<&str> = self
            .release
            .article(serving.engine.as_str())
            .and_then(|article| article.meta.field("recipes"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let listed: Vec<&str> = SETUP_VERBS
            .into_iter()
            .filter(|verb| declared.contains(verb))
            .collect();
        if listed.is_empty() {
            // An engine with no recipe has nothing to list, the model's fetch included: such a
            // plan lists no action and could not be carried out as it stands.
            return found;
        }
        let mut next = serving.first;
        // The model goes into the store once the engine is there and before anything serves it.
        let mut stored = false;
        // The model's file and each of its parts, each fetched as its own artifact (the
        // knowledge base's R-K07-4). A build that is a folder is every file of the folder,
        // each pin once (spec F04, D-F04-175; D-F09-98), and then the folder laid out of them.
        let folder = folder_of(&self.catalog, serving);
        let mut files = vec![serving.artifact.clone()];
        files.extend(parts_of(&self.catalog, serving).into_values());
        for file in folder {
            if !files.contains(&file.artifact) {
                files.push(file.artifact.clone());
            }
        }
        let store = |found: &mut EngineSteps, next: &mut u32| {
            for file in &files {
                let made = store_model_found(
                    &serving.slot,
                    file,
                    self.release,
                    facts,
                    *next,
                    self.adopted(file),
                );
                list_builtin(found, next, BuiltinAction::StoreModel, made);
            }
            if !folder.is_empty() {
                let made = store_model_folder(
                    &serving.slot,
                    &serving.model,
                    &serving.artifact,
                    folder,
                    self.release,
                    *next,
                );
                list_builtin(found, next, BuiltinAction::StoreModelFolder, made);
            }
        };
        for verb in listed {
            let own = ENGINE_VERBS.contains(&verb);
            if own && !serving.with_engine {
                continue;
            }
            if !own && !stored {
                stored = true;
                store(&mut found, &mut next);
            }
            let id = format!("{}/{verb}", serving.engine);
            let mut stepped = self.recipe_step(&id, serving, facts, next);
            // An engine kept off the network on Windows is kept so by a firewall rule, which
            // needs an administrator: when the grant and the helper allow it, the rule is added
            // right before the recipe that registers the engine, so that it is there at the
            // engine's first start (spec F10, D-F10-69).
            if let Ok(done) = &stepped
                && let Some(program) = self.firewall_for(&done.actions)
            {
                let action = firewall_rule(&program, next);
                found.steps.push(plan_step(
                    BuiltinAction::Firewall.as_str(),
                    None,
                    std::slice::from_ref(&action),
                ));
                found.actions.push(action);
                next += 1;
                stepped = self.recipe_step(&id, serving, facts, next);
            }
            match stepped {
                Ok(stepped) => {
                    // The variant a plan names for a slot is its engine's install recipe's.
                    if own && found.variant.is_none() {
                        found.variant.clone_from(&stepped.step.variant);
                    }
                    next = next
                        .saturating_add(u32::try_from(stepped.actions.len()).unwrap_or(u32::MAX));
                    found
                        .bindings
                        .insert(KbRef::from(id.as_str()), stepped.bindings);
                    found.steps.push(stepped.step);
                    found.actions.extend(stepped.actions);
                    found.alternates.extend(stepped.alternates);
                    found.unlisted.extend(stepped.unlisted);
                }
                Err(blocker) => found.blockers.push(blocker),
            }
        }
        if !stored {
            store(&mut found, &mut next);
        }
        if found.blockers.is_empty() {
            found.preview = preview(&found.actions, self.release, facts);
        } else {
            // Half a list is not a list: a choice whose recipes are not all offered lists none.
            found.steps.clear();
            found.actions.clear();
            found.bindings.clear();
            found.alternates.clear();
            found.unlisted.clear();
        }
        found
    }
}

/// One recipe as a step of a plan: the step, its actions, its parameters' values, and the
/// variants a failed step of it may switch to (spec F04, D-F04-133).
struct Stepped {
    step: PlanStep,
    actions: Vec<Action>,
    bindings: Vec<Binding>,
    alternates: Vec<fire_types::Alternate>,
    unlisted: Vec<String>,
}

/// The container runtimes the profile reports the machine has (spec F02, D-F02-55): a recipe that
/// pulls an image or runs a container is planned only where one is (spec F04, D-F04-131).
fn runtimes(profile: &MachineProfile) -> Vec<fire_types::ContainerRuntime> {
    profile.os.container.installed.clone().unwrap_or_default()
}

/// What a review says before the recipe's own reason why no way without an administrator fits.
pub const WHY_NO_OTHER_WAY: &str = "why no way without one fits";

/// What a review says in its place when the recipe states no reason (spec F04, D-F04-140).
pub const RECIPE_DOES_NOT_SAY: &str = "the recipe does not say";

/// What a recipe of `serving`'s choice reads its parameters from: the facts, the slot, the
/// model, what the plan's memory rests on and claims, and the values declared retries gave it.
fn sources_for<'a>(
    serving: &'a Serving,
    facts: &'a dyn Facts,
    recipe: &KbRef,
    catalog: &Catalog,
) -> Sources<'a> {
    let mut sources = Sources::of(facts);
    sources.slot = Some(&serving.slot);
    sources.model = Some(ModelSource {
        id: serving.model.clone(),
        artifact: serving.artifact.clone(),
        parts: parts_of(catalog, serving),
        folder: !folder_of(catalog, serving).is_empty(),
    });
    sources.serve = Some(serving.serve);
    sources.claim.clone_from(&serving.claim);
    if let Some(retried) = serving.retried.get(recipe) {
        sources.retried.clone_from(retried);
    }
    sources
}

/// The parts of the chosen file, by role, as the catalog joined them (the knowledge base's
/// R-K07-4). Empty for a model of one file.
fn parts_of(catalog: &Catalog, serving: &Serving) -> std::collections::BTreeMap<String, KbRef> {
    catalog
        .entry(serving.model.as_str())
        .and_then(|entry| entry.artifact(serving.artifact.as_str()))
        .map(|file| {
            file.parts
                .iter()
                .map(|part| (part.role.clone(), part.artifact.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// The folder of the chosen build, every file of it, as the catalog joined it (spec F05,
/// D-F05-34). Empty for a build that is one file, and for one whose folder the catalog refused.
fn folder_of<'c>(catalog: &'c Catalog, serving: &Serving) -> &'c [fire_types::CatalogFolderFile] {
    catalog
        .entry(serving.model.as_str())
        .and_then(|entry| entry.artifact(serving.artifact.as_str()))
        .map_or(&[], |file| file.folder.as_slice())
}

/// One built-in action as a step of the list, at the next position, or why the list is not
/// offered: a built-in that is refused is a blocker of the whole choice, as a recipe's is.
fn list_builtin(
    found: &mut EngineSteps,
    next: &mut u32,
    builtin: BuiltinAction,
    made: Result<Action, fire_recipe::Finding>,
) {
    let id = builtin.as_str();
    match made {
        Ok(action) => {
            *next += 1;
            found
                .steps
                .push(plan_step(id, None, std::slice::from_ref(&action)));
            found.actions.push(action);
        }
        Err(finding) => found
            .blockers
            .push(refused(id, finding.code, &finding.detail)),
    }
}

/// Why a knob of a tuning article is not tried (spec F06, D-F06-41): no recipe of the slot
/// registers an instance; the article orders a knob it does not describe; the knob is no
/// parameter of the recipe that registers the instance; the plan gives that parameter no
/// value; a bound or a list the knob names is not known on this machine.
const NO_RECIPE_REGISTERS: &str = "NO_RECIPE_REGISTERS";
const KNOB_NOT_DESCRIBED: &str = "KNOB_NOT_DESCRIBED";
const NOT_A_PARAMETER: &str = "NOT_A_PARAMETER";
/// A knob states a field this build does not read (spec F06, D-F06-105).
const KNOB_NOT_UNDERSTOOD: &str = "KNOB_NOT_UNDERSTOOD";
/// A knob's `when` does not hold here, or cannot be judged (D-F06-106).
const NOT_APPLICABLE: &str = "NOT_APPLICABLE";
/// A knob may change the answer and states no check (D-F06-106).
const ANSWER_NOT_CHECKED: &str = "ANSWER_NOT_CHECKED";
/// What a knob does to memory cannot be weighed: its base has no factor (D-F06-106). A term
/// the plan does not hold is found where the plan is, by the run.
const MEMORY_NOT_PLANNED: &str = "MEMORY_NOT_PLANNED";

/// The fields of a tuning article's knob this build reads (spec F06, D-F06-41, D-F06-105).
const KNOB_FIELDS: [&str; 12] = [
    "id",
    "flag",
    "values",
    "range",
    "values_from",
    "effect",
    "basis",
    "note",
    "answer",
    "memory",
    "when",
    "check",
];

/// What a knob of a tuning article states beyond its values (spec F06, D-F06-105). `None`:
/// it states a field this build does not read, or one it cannot read.
struct KnobStated {
    answer: fire_types::tuning::Answer,
    memory: Vec<fire_types::tuning::TermScale>,
    when: Option<fire_types::kb::Predicate>,
    check: Vec<fire_types::service::ServiceProbe>,
}

impl KnobStated {
    fn read(knob: &Value) -> Option<Self> {
        let object = knob.as_object()?;
        if object
            .keys()
            .any(|field| !KNOB_FIELDS.contains(&field.as_str()))
        {
            return None;
        }
        let answer = match object.get("answer") {
            None => fire_types::tuning::Answer::Same,
            Some(answer) => serde_json::from_value(answer.clone()).ok()?,
        };
        let memory = match object.get("memory") {
            None => Vec::new(),
            Some(Value::String(none)) if none == "none" => Vec::new(),
            Some(memory @ Value::Array(_)) => serde_json::from_value(memory.clone()).ok()?,
            Some(_) => return None,
        };
        let when = match object.get("when") {
            None => None,
            Some(when) => Some(serde_json::from_value(when.clone()).ok()?),
        };
        let check = match object.get("check") {
            None => Vec::new(),
            Some(check) => serde_json::from_value(check.clone()).ok()?,
        };
        Some(Self {
            answer,
            memory,
            when,
            check,
        })
    }
}
const NO_PLAN_VALUE: &str = "NO_PLAN_VALUE";
const VALUE_NOT_KNOWN: &str = "VALUE_NOT_KNOWN";

/// A list a tuning article may name that Fire computes from the machine rather than reads as a
/// fact (spec F06, D-F06-41): the counts of physical cores the probe states.
const PHYSICAL_CORE_OPTIONS: &str = "profile.physical_core_options";

/// The other such list (the knowledge base's R-K07-9, its D-K07-37): the thread counts a tuning
/// of the plan's thread count may try, one fewer first.
const THREAD_OPTIONS: &str = "profile.thread_options";

impl Site<'_> {
    /// The backend the variant of the engine's `install` recipe this machine selects states
    /// (spec F09, D-F09-70). The variant is selected as a plan selects it — the same function,
    /// the same build — over the machine's facts alone: a ranking is made before there is a
    /// plan. `None`: the release carries no such recipe, no variant applies, or the one that
    /// does states no backend.
    fn installed_backend(&self, engine: &KbRef) -> Option<Backend> {
        let entry = self.release.recipe(&format!("{engine}/install"))?;
        let recipe = read(entry).ok()?;
        self.with_facts(|facts| {
            select(&recipe, self.release, facts, &self.build)
                .variant()
                .and_then(|variant| variant.backend)
        })
    }

    /// The parameters of `recipe` as the run resolves them for `serving`: the values the steps
    /// run with, retried values included.
    fn bindings(
        &self,
        recipe: &Recipe,
        serving: &Serving,
        facts: &dyn Facts,
    ) -> Option<Vec<Binding>> {
        let selection = select(recipe, self.release, facts, &self.build);
        let sources = sources_for(serving, facts, &recipe.id, &self.catalog);
        Some(
            resolve(recipe, &selection, &sources, self.release, 1)
                .ok()?
                .bindings,
        )
    }

    /// The values a knob states, as the article writes them: its `values`; every whole
    /// number of its `range` that the parameter's own range holds; or the list it names with
    /// `values_from`. `None`: a bound or a list it names is not known on this machine.
    fn knob_values(
        &self,
        knob: &Value,
        recipe: &Recipe,
        name: &str,
        base: &fire_types::ParamValue,
        facts: &dyn Facts,
    ) -> Option<Vec<Value>> {
        if let Some(values) = knob.get("values").and_then(Value::as_array) {
            return Some(values.clone());
        }
        if let Some(range) = knob.get("range") {
            let bound = |at: &str| -> Option<i64> {
                match range.get(at)? {
                    Value::Number(number) => number.as_i64(),
                    Value::String(named) => match self.computed(named, base, facts)?.as_slice() {
                        [one] => Some(*one),
                        _ => None,
                    },
                    _ => None,
                }
            };
            let (mut from, mut to) = (bound("from")?, bound("to")?);
            // Only what the parameter can take is listed: its own range bounds the knob's.
            if let Some(own) = recipe.params.get(name).and_then(|param| param.range) {
                from = from.max(own.min);
                to = to.min(own.max);
            }
            return Some((from..=to).map(Value::from).collect());
        }
        let named = knob.get("values_from").and_then(Value::as_str)?;
        Some(
            self.computed(named, base, facts)?
                .into_iter()
                .map(Value::from)
                .collect(),
        )
    }

    /// One knob of a tuning article as a tuning of this choice can vary it (spec F06, D-F06-41,
    /// D-F06-105, D-F06-106), with the values left out for want of a factor; or the code of why
    /// it cannot be tried. `facts` are the machine's and the plan's; `asked`, what a `when` is
    /// asked of, the choice's besides.
    fn knob(
        &self,
        knob: &Value,
        id: &str,
        recipe: &Recipe,
        bindings: &[Binding],
        (facts, asked): (&dyn Facts, &dyn Facts),
    ) -> Result<(Knob, Vec<Value>), &'static str> {
        if !recipe.params.contains_key(id) {
            return Err(NOT_A_PARAMETER);
        }
        // A check is read from the release, as a definition's proof is: one whose body the
        // release does not carry cannot be asked.
        let stated = KnobStated::read(knob)
            .filter(|stated| {
                stated.check.iter().all(|probe| {
                    probe
                        .http
                        .body_ref
                        .as_deref()
                        .is_none_or(|body| self.release.file(body).is_some())
                })
            })
            .ok_or(KNOB_NOT_UNDERSTOOD)?;
        if let Some(when) = &stated.when
            && !fire_kb::evaluate(when, asked, &Context::default()).holds()
        {
            return Err(NOT_APPLICABLE);
        }
        if stated.answer == fire_types::tuning::Answer::MayChange && stated.check.is_empty() {
            return Err(ANSWER_NOT_CHECKED);
        }
        let base = bindings
            .iter()
            .find(|binding| binding.name == id)
            .map(|binding| binding.value.clone())
            .ok_or(NO_PLAN_VALUE)?;
        let written = self
            .knob_values(knob, recipe, id, &base, facts)
            .ok_or(VALUE_NOT_KNOWN)?;
        // A knob that changes memory is weighed by its factors: a base without one cannot be,
        // and a value without one is not tried.
        let factored = |value: &fire_types::action::ParamValue| {
            let written = plain_value(value);
            stated
                .memory
                .iter()
                .all(|scale| scale.factor(&written).is_some())
        };
        if !factored(&base) {
            return Err(MEMORY_NOT_PLANNED);
        }
        let mut values = vec![base];
        let mut dropped = Vec::new();
        for value in written
            .iter()
            .filter_map(|written| fire_recipe::tried_value(recipe, id, written))
        {
            if values.contains(&value) {
                continue;
            }
            if factored(&value) {
                values.push(value);
            } else {
                dropped.push(plain_value(&value));
            }
        }
        Ok((
            Knob {
                name: id.to_owned(),
                values,
                answer: stated.answer,
                memory: stated.memory,
                check: stated.check,
            },
            dropped,
        ))
    }

    /// A value a tuning article names that Fire computes at plan time (spec F06, D-F06-41).
    ///
    /// `profile.physical_core_options` is the counts of physical cores the probe states — the
    /// cores of the fastest kind, and the physical cores of every kind — each once, smallest
    /// first: the thread counts of whole cores a process can be given.
    ///
    /// `profile.thread_options` (the knowledge base's R-K07-9) is, in this order and each once:
    /// the plan's own count less one, where that leaves at least one; then each count of
    /// `profile.physical_core_options`; then the logical processors, where they are more than
    /// every count of physical cores. The first is tried first, and a tuning's stop rule ends
    /// at the first that gains too little; that one fewer helps is the knowledge base's
    /// proposal. `base` is the plan's value of the knob's parameter.
    ///
    /// Any other name is read as a fact of the machine or the plan that holds one whole
    /// number. `None`: the name is not one this build computes, or what it rests on is not
    /// known here.
    fn computed(
        &self,
        name: &str,
        base: &fire_types::ParamValue,
        facts: &dyn Facts,
    ) -> Option<Vec<i64>> {
        if name == PHYSICAL_CORE_OPTIONS {
            return physical_core_options(&self.profile.cpu.cores);
        }
        if name == THREAD_OPTIONS {
            let planned = match base {
                fire_types::ParamValue::Int(count) => Some(*count),
                _ => None,
            };
            return thread_options(&self.profile.cpu.cores, planned);
        }
        let path: fire_types::kb::FactPath = name.parse().ok()?;
        let number = facts.fact(&path)?.number()?;
        // A fact travels as floating point: only a whole number is one, and it is not rounded.
        if number.fract() != 0.0 {
            return None;
        }
        Some(vec![format!("{number:.0}").parse().ok()?])
    }
}

/// The counts of physical cores the probe states — the cores of the fastest kind, and the
/// physical cores of every kind — each once, smallest first (spec F06, D-F06-41). `None`: the
/// probe states neither.
fn physical_core_options(cores: &fire_types::CpuCores) -> Option<Vec<i64>> {
    let mut options: Vec<i64> = [cores.performance, cores.physical]
        .into_iter()
        .flatten()
        .filter(|count| *count > 0)
        .map(i64::from)
        .collect();
    options.sort_unstable();
    options.dedup();
    (!options.is_empty()).then_some(options)
}

/// `profile.thread_options` (the knowledge base's R-K07-9): the plan's thread count less one
/// where that is at least one, then each count of [`physical_core_options`], then the logical
/// processors where they exceed every physical count — whole numbers, each once, in that order.
/// `None`: none of the three is known.
fn thread_options(cores: &fire_types::CpuCores, planned: Option<i64>) -> Option<Vec<i64>> {
    let mut options: Vec<i64> = Vec::new();
    let mut add = |count: i64| {
        if count >= 1 && !options.contains(&count) {
            options.push(count);
        }
    };
    if let Some(planned) = planned {
        add(planned - 1);
    }
    let physical = physical_core_options(cores).unwrap_or_default();
    for count in &physical {
        add(*count);
    }
    let logical = i64::from(cores.logical);
    if physical.iter().all(|count| logical > *count) {
        add(logical);
    }
    (!options.is_empty()).then_some(options)
}

/// A recipe that is not offered whole, as what stands in a choice's way. The detail begins
/// with the action's code, as F04 spells it.
/// Why a recipe selects nothing, in sentences: the code's, led by the nearest variant and the
/// first condition it misses where none applies (spec F04, D-F04-186), then the facts not known
/// and what was passed over.
fn nothing_selected(selection: &fire_recipe::Selection<'_>, code: ActionCode) -> String {
    let mut detail = code.sentence().to_owned();
    // Where no variant applies, the nearest and the first condition it misses lead, so
    // that a person under a floor is told which (spec F04, D-F04-186; `R-K15-11`).
    if let Some(nearest) = selection.nearest() {
        detail = format!(
            "{}: {}. {} {}",
            nearest.variant,
            nearest.first,
            detail,
            nearest_sentence(nearest.unmet)
        );
    }
    if !selection.unknown().is_empty() {
        detail = format!(
            "{detail} Not known on this machine: {}.",
            selection.unknown().join(", ")
        );
    }
    // A variant whose conditions hold and that was still passed over says why, in its
    // own sentence: a `pkg` from a repository names the withdrawal (D-F04-141).
    let passed_over: Vec<String> = selection
        .reasons()
        .iter()
        .filter(|reason| reason.code != ActionCode::VariantNone)
        .map(|reason| match &reason.step {
            Some(step) => format!("`{}`, step `{step}`: {}", reason.variant, reason.detail),
            None => format!("`{}`: {}", reason.variant, reason.detail),
        })
        .collect();
    if !passed_over.is_empty() {
        detail = format!("{detail} Passed over: {}.", passed_over.join("; "));
    }
    detail
}

/// How near the variant a refusal names came (D-F04-186).
fn nearest_sentence(unmet: usize) -> String {
    if unmet == 1 {
        "That variant comes nearest: it is the one condition it misses.".to_owned()
    } else {
        format!("That variant comes nearest: it misses {unmet} conditions, and that is the first.")
    }
}

fn refused(recipe: &str, code: ActionCode, detail: &str) -> Blocker {
    Blocker {
        code: ViolationCode::Recipe,
        recipe: recipe.to_owned(),
        detail: format!("{}: {detail}", word(&code)),
    }
}

/// One recipe, or the built-in that stores a model, as a step of a plan. Everything it says is
/// read off its actions: its class is the highest among them, its consent and its downloads
/// are theirs, and how it is undone is the strongest thing any of them states.
fn plan_step(recipe: &str, variant: Option<String>, actions: &[Action]) -> PlanStep {
    let mut consent: Vec<String> = Vec::new();
    let mut downloads: Vec<PlanDownload> = Vec::new();
    for action in actions {
        for flag in action.consent().iter().map(word) {
            if !consent.contains(&flag) {
                consent.push(flag);
            }
        }
        if let ActionBody::Fetch { pin } | ActionBody::StoreModel { pin, .. } = action.body() {
            downloads.push(PlanDownload {
                artifact: KbRef::from(pin.id.as_str()),
                bytes: pin.bytes,
            });
        }
    }
    PlanStep {
        n: 0,
        recipe: KbRef::from(recipe),
        variant,
        safety: actions
            .iter()
            .map(Action::safety)
            .max()
            .unwrap_or(SafetyClass::S0),
        consent,
        downloads,
        undo: actions
            .iter()
            .map(Action::undo)
            .max_by_key(|undo| match undo {
                UndoKind::Irreversible => 4,
                UndoKind::Declared => 3,
                UndoKind::Auto => 2,
                UndoKind::Kept => 1,
                UndoKind::None => 0,
            })
            .unwrap_or(UndoKind::None),
        elevated_because: None,
        with_grant: None,
        shared_by: Vec::new(),
    }
}

/// A machine's facts as a condition of the knowledge base reads them, with a plan's own
/// behind them: what an action that reads the machine while a plan is carried out is handed.
/// It is one reading; whoever carries the run makes another when the machine is read again.
#[derive(Debug, Clone)]
pub struct MachineFacts {
    derived: JsonFacts,
    probed: JsonFacts,
    best: Option<String>,
    plan: JsonFacts,
}

impl Facts for MachineFacts {
    fn fact(&self, path: &fire_types::kb::FactPath) -> Option<fire_kb::FactValue> {
        if let Some(found) = self.derived.fact(path) {
            return Some(found);
        }
        let bound = self
            .best
            .as_deref()
            .and_then(|device| self.probed.with_device(device));
        let profile: &dyn Facts = bound.as_deref().unwrap_or(&self.probed);
        profile.fact(path).or_else(|| self.plan.fact(path))
    }
}

impl Site<'_> {
    /// This machine's facts, with `plan`'s own: the context of its first slot that has one,
    /// and the sequences every plan of this milestone is made for.
    pub fn facts_with(&self, plan: &fire_types::Plan) -> MachineFacts {
        // The plan's document states a context per slot and not the sequences: one that
        // is absent is not there to read, and is never taken to be one.
        let own = ServeFacts {
            context: plan.slots.iter().find_map(|slot| slot.context),
            ..ServeFacts::default()
        };
        MachineFacts {
            derived: self.derived.clone(),
            probed: self.probed.clone(),
            best: self
                .summary
                .as_ref()
                .and_then(|summary| summary.best_device_id.clone()),
            // A plan of several slots has no one slot to state.
            plan: plan_facts(&own, None),
        }
    }
}

/// The plan's own facts for one choice, as a recipe reads them: `plan.context`,
/// `plan.sequences`, `plan.layers_on_device` and `plan.split`, and `plan.slot`, the slot the
/// choice is for (the knowledge base's R-K07-2; spec F09, D-F09-122). One that is absent is not
/// there to read, and is never a nought.
/// A parameter's value as a knob's values and factors write it: the value alone.
fn plain_value(value: &fire_types::action::ParamValue) -> Value {
    serde_json::to_value(value)
        .ok()
        .and_then(|written| written.get("value").cloned())
        .unwrap_or(Value::Null)
}

/// The facts of the plan's choice a tuning article's `when` may ask (spec F06, D-F06-105):
/// `plan.intent`, `plan.backend`, `plan.placement` and `plan.moe`. One not known is left out,
/// so a term that reads it is unknown and its predicate does not hold.
fn chosen_facts(chosen: &Chosen, moe: Option<bool>) -> JsonFacts {
    let mut plan = serde_json::Map::new();
    if let Some(intent) = chosen
        .intent
        .and_then(|intent| serde_json::to_value(intent).ok())
    {
        plan.insert("intent".to_owned(), intent);
    }
    if let Some(backend) = chosen.backend {
        plan.insert("backend".to_owned(), Value::from(backend.as_str()));
    }
    if let Some(placement) = chosen
        .placement
        .and_then(|placement| serde_json::to_value(placement).ok())
    {
        plan.insert("placement".to_owned(), placement);
    }
    if let Some(moe) = moe {
        plan.insert("moe".to_owned(), Value::from(moe));
    }
    JsonFacts::new(serde_json::json!({ "plan": plan }))
}

fn plan_facts(serve: &ServeFacts, slot: Option<&str>) -> JsonFacts {
    let mut document = Value::Object(serde_json::Map::new());
    if let Some(slot) = slot {
        document["plan"]["slot"] = Value::from(slot);
    }
    for (name, value) in serve.facts() {
        // A fact's name is a path into the document: `plan.context` is `context` of `plan`.
        let mut at = &mut document;
        for part in name.split('.') {
            at = &mut at[part];
        }
        *at = value;
    }
    JsonFacts::new(document)
}

/// The processor as a device, as the class rules name it.
const PROCESSOR: &str = "cpu";

/// Whether a card reports that it can run a backend.
///
/// Only a status of `ok` counts: the probe saw the vendor's loader enumerate the device. A
/// status nobody could read is not taken for a yes. The two majors of one toolkit share the
/// probe's one status, and are told apart by the highest major the installed driver supports.
fn card_runs(card: &GpuFacts, backend: Backend) -> bool {
    let major = |least: u32| {
        card.driver
            .max_cuda
            .as_deref()
            .and_then(|version| version.split('.').next())
            .and_then(|major| major.parse::<u32>().ok())
            .is_some_and(|found| found >= least)
    };
    let status = match backend {
        Backend::Cuda12 if major(12) => card.backends.cuda,
        Backend::Cuda13 if major(13) => card.backends.cuda,
        Backend::Rocm => card.backends.rocm,
        Backend::Vulkan => card.backends.vulkan,
        Backend::Sycl => card.backends.sycl,
        Backend::Metal => card.backends.metal,
        Backend::Directml => card.backends.directml,
        // The processor is not a card, and the probe reports no status for the rest.
        _ => return false,
    };
    status == BackendStatus::Ok
}

/// A closed enumeration as the word it is written with.
fn word<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The host an address names: what stands between the scheme and the first slash.
fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    (!host.is_empty()).then(|| host.to_owned())
}

/// One excerpt, in the shape the brains read. The knowledge-base client leaves the heading and
/// the anchor out for an article's brief, which has neither.
fn snippet(found: fire_kb::Snippet) -> Snippet {
    Snippet {
        article_id: found.article_id,
        title: found.title,
        heading: found.heading.unwrap_or_default(),
        anchor: found.anchor.unwrap_or_default(),
        text: found.text,
        tokens: usize::try_from(found.tokens).unwrap_or(usize::MAX),
        kind: word(&found.kind),
    }
}

impl Knowledge for Site<'_> {
    fn release(&self) -> u64 {
        self.release.release()
    }

    fn grant(&self) -> Option<SafetyClass> {
        Some(self.granted())
    }

    fn prompt(&self, state: RunState) -> Result<PromptTemplate, KnowledgeError> {
        // The same reader the command's brain commands use, over the same compiled index.
        let index = serde_json::to_value(self.release.prompts()).map_err(|error| {
            KnowledgeError::Malformed {
                what: "the prompts index of the release".to_owned(),
                reason: error.to_string(),
            }
        })?;
        compiled::prompt(&index, state)
    }

    fn briefing(&self, slot: &str) -> Vec<Snippet> {
        let wanted = match serde_json::from_value::<Slot>(Value::String(slot.to_owned())) {
            Ok(slot) => Filter::default().for_slot(slot),
            Err(_) => Filter::default(),
        };
        let applicable = self.applicable(&wanted);
        let guides: Vec<String> = BRIEFED_DECISIONS
            .iter()
            .flat_map(|decides| guides_that_decide(self.release, decides))
            .filter(|guide| applicable.contains(guide))
            .collect();
        if guides.is_empty() {
            return Vec::new();
        }
        self.excerpts(
            &RetrieveRequest::new(guides)
                .with_budget(EXCERPT_TOKENS, fire_brain::context::SNIPPETS_MAX),
        )
    }

    fn search(&self, query: &str, k: u8) -> Vec<Snippet> {
        let applicable = self.applicable(&Filter::default());
        self.excerpts(
            &RetrieveRequest::new(applicable)
                .asking(query)
                .with_budget(EXCERPT_TOKENS, usize::from(k)),
        )
    }

    fn questions(&self) -> Vec<PreparedQuestion> {
        // An entry this build cannot read is not offered: a question with half its options is
        // worse than no question.
        self.release
            .prompts()
            .questions
            .iter()
            .filter_map(|entry| {
                serde_json::from_value::<QuestionEntry>(Value::Object(
                    entry.clone().into_iter().collect(),
                ))
                .ok()
            })
            .map(|entry| PreparedQuestion {
                id: entry.id,
                text: entry.text,
                options: entry
                    .options
                    .into_iter()
                    .map(|option| CardOption {
                        id: option.id,
                        label: option.label,
                    })
                    .collect(),
            })
            .collect()
    }

    fn reasons(&self) -> Vec<PreparedReason> {
        self.release
            .prompts()
            .reasons
            .iter()
            .filter_map(|entry| {
                serde_json::from_value::<ReasonEntry>(Value::Object(
                    entry.clone().into_iter().collect(),
                ))
                .ok()
            })
            .map(|entry| PreparedReason {
                id: entry.id,
                text: entry.text,
            })
            .collect()
    }

    fn residency_rule(&self) -> Option<crate::residency::HeldRule> {
        // The release's `policy/residency.yaml`: the first rule whose `when` holds over the
        // machine and its derived summary (spec F09, D-F09-95). A policy this Fire cannot read
        // is no policy, and the plan falls back and says so.
        let policy = ResidencyPolicy::from_open(self.release.policy().residency.as_ref()?).ok()?;
        self.with_facts(|facts| {
            policy
                .rules
                .iter()
                .find(|rule| fire_kb::evaluate(&rule.when, facts, &Context::default()).holds())
                .map(|rule| crate::residency::HeldRule {
                    id: rule.id.clone(),
                    resident: rule.resident.clone(),
                    on_demand: rule.on_demand.clone(),
                    idle_unload_s: rule.idle_unload_s,
                })
        })
    }

    fn usable_engines(&self, slot: Slot) -> Vec<KbRef> {
        self.applicable(&Filter::of_type(ArticleType::Engine).for_slot(slot))
            .iter()
            .map(|engine| KbRef::from(engine.as_str()))
            .collect()
    }

    fn backend(&self, engine: &KbRef) -> Option<Backend> {
        // The backend the engine's install variant for this machine states: what the build
        // the plan would install runs a model on (spec F09, D-F09-70).
        if let Some(installed) = self.installed_backend(engine) {
            return Some(installed);
        }
        // Where no variant is selected, or the selected one states none: the backends the
        // engine's article lists for this operating system and architecture, in the article's
        // order, the first one this machine's best device can run.
        let family = word(&self.profile.os.family);
        let arch = word(&self.profile.os.arch);
        let listed: Vec<Backend> = self
            .release
            .article(engine.as_str())
            .and_then(|article| article.meta.field("platforms"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|platform| {
                platform.get("os").and_then(Value::as_str) == Some(family.as_str())
                    && platform.get("arch").and_then(Value::as_str) == Some(arch.as_str())
            })
            .and_then(|platform| platform.get("backends"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|backend| serde_json::from_value(backend.clone()).ok())
            .collect();
        let device = self.summary.as_ref()?.best_device_id.as_deref()?;
        if device == PROCESSOR {
            return listed.into_iter().find(|backend| *backend == Backend::Cpu);
        }
        let card = self
            .profile
            .gpus
            .iter()
            .find(|gpu| gpu.id.as_str() == device)?;
        listed.into_iter().find(|backend| card_runs(card, *backend))
    }

    fn after_failure(
        &self,
        serving: &Serving,
        failed: &fire_types::StepRef,
        retries: u32,
    ) -> Option<AfterFailure> {
        let step = failed.id.as_deref()?;
        let recipe = read(self.release.recipe(failed.recipe.as_str())?).ok()?;
        let variant = recipe
            .variants
            .iter()
            .find(|variant| Some(&variant.id) == failed.variant.as_ref())?;
        let plan = plan_facts(&serving.serve, Some(&serving.slot));
        self.with_facts(|machine| {
            let facts = ChainedFacts::new(vec![machine, &plan as &dyn Facts]);
            // The values the step last ran with: the recipe resolved as the run resolved it.
            let bindings = self.bindings(&recipe, serving, &facts)?;
            let alternatives = fire_recipe::alternatives(
                &recipe,
                variant,
                step,
                &facts,
                &bindings,
                retries,
                &fire_recipe::Limits::default(),
            );
            let changes = alternatives
                .eligible
                .iter()
                .filter_map(|alternative| {
                    let (param, with) = alternative.with.as_ref()?.iter().next()?;
                    let after = fire_recipe::retry_value(&recipe, &bindings, param, with)?;
                    let before = bindings
                        .iter()
                        .find(|binding| &binding.name == param)?
                        .value
                        .clone();
                    Some(RetryChange {
                        alt: alternative.alt.clone(),
                        param: param.clone(),
                        before,
                        after,
                    })
                })
                .collect();
            Some(AfterFailure {
                recipe: recipe.id.clone(),
                alternatives,
                changes,
            })
        })
    }

    fn steps(&self, serving: &Serving) -> EngineSteps {
        let plan = plan_facts(&serving.serve, Some(&serving.slot));
        // One chain of facts for everything a recipe reads: what the class rules derive, the
        // profile with its best device, then the plan's own (spec F09, D-F09-45).
        self.with_facts(|machine| {
            let facts = ChainedFacts::new(vec![machine, &plan as &dyn Facts]);
            self.listed(serving, &facts)
        })
    }

    fn switched(
        &self,
        serving: &Serving,
        recipe: &KbRef,
        (step, alt): (&str, &str),
        first: u32,
    ) -> Option<Vec<Action>> {
        let recipe = read(self.release.recipe(recipe.as_str())?).ok()?;
        let plan = plan_facts(&serving.serve, Some(&serving.slot));
        self.with_facts(|machine| {
            let facts = ChainedFacts::new(vec![machine, &plan as &dyn Facts]);
            let selection = select(&recipe, self.release, &facts, &self.build);
            let chosen = selection.variant()?;
            let sources = sources_for(serving, &facts, &recipe.id, &self.catalog);
            let (listed, _) =
                fire_recipe::switches(&recipe, chosen, &sources, self.release, &self.build, first);
            listed
                .into_iter()
                .find(|switch| switch.step == step && switch.alt == alt)
                .map(|switch| switch.actions)
        })
    }

    fn tuning_of(&self, serving: &Serving, chosen: &Chosen) -> TuningSpace {
        let mut space = TuningSpace::default();
        // The tuning article for the engine that applies to this machine and this slot.
        let wanted = match serde_json::from_value::<Slot>(Value::String(serving.slot.clone())) {
            Ok(slot) => Filter::of_type(ArticleType::Tuning).for_slot(slot),
            Err(_) => Filter::of_type(ArticleType::Tuning),
        };
        let Some(article) = self
            .applicable(&wanted)
            .into_iter()
            .filter_map(|id| self.release.article(&id))
            .find(|article| {
                article.meta.field("engine").and_then(Value::as_str)
                    == Some(serving.engine.as_str())
            })
        else {
            return space;
        };
        space.article = Some(KbRef::from(article.id.as_str()));
        let field = |name: &str| article.meta.field(name);
        space.budget_seconds = field("budget")
            .and_then(|budget| budget.get("seconds"))
            .and_then(Value::as_u64);
        space.stop_gain_below_percent = field("stop")
            .and_then(|stop| stop.get("gain_below_percent"))
            .and_then(Value::as_f64);
        let knobs: Vec<&Value> = field("knobs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .collect();
        let id_of = |knob: &&Value| knob.get("id").and_then(Value::as_str).map(str::to_owned);
        // The article's order, then every knob it does not order, as it lists them.
        let mut order: Vec<String> = field("order")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        for id in knobs.iter().filter_map(id_of) {
            if !order.contains(&id) {
                order.push(id);
            }
        }

        // The recipe whose step registers the slot's instance: its parameters are what a
        // configuration of the instance can change.
        let plan = plan_facts(&serving.serve, Some(&serving.slot));
        // What a knob's `when` may ask of the choice besides (D-F06-105).
        let moe = self
            .catalog
            .entries
            .iter()
            .find(|entry| entry.model.id == serving.model.as_str())
            .map(|entry| entry.model.params.moe);
        let about = chosen_facts(chosen, moe);
        self.with_facts(|machine| {
            let facts = ChainedFacts::new(vec![machine, &plan as &dyn Facts]);
            let asked = ChainedFacts::new(vec![machine, &plan as &dyn Facts, &about]);
            let registers = self.listed(serving, &facts).actions.into_iter().find(|action| {
                matches!(
                    action.body(),
                    ActionBody::Service { op: ServiceOp::Register, slot, .. } if *slot == serving.slot
                )
            });
            let Some(recipe) = registers
                .and_then(|action| self.release.recipe(action.step().recipe.as_str()))
                .and_then(|entry| read(entry).ok())
            else {
                space.left_out = order
                    .into_iter()
                    .map(|id| (id, NO_RECIPE_REGISTERS.to_owned()))
                    .collect();
                return;
            };
            space.recipe = Some(recipe.id.clone());
            let bindings = self.bindings(&recipe, serving, &facts).unwrap_or_default();
            for id in order {
                let Some(knob) = knobs.iter().find(|knob| id_of(knob).as_deref() == Some(&id))
                else {
                    space.left_out.push((id, KNOB_NOT_DESCRIBED.to_owned()));
                    continue;
                };
                match self.knob(knob, &id, &recipe, &bindings, (&facts, &asked)) {
                    Ok((found, dropped)) => {
                        space
                            .dropped
                            .extend(dropped.into_iter().map(|value| (id.clone(), value)));
                        space.knobs.push(found);
                    }
                    Err(code) => space.left_out.push((id, code.to_owned())),
                }
            }
        });
        // Every knob that leaves the answer as it is before every one that may change it,
        // each group in the article's order (D-F06-106).
        space
            .knobs
            .sort_by_key(|knob| knob.answer == fire_types::tuning::Answer::MayChange);
        space
    }

    fn untested(&self, artifact: &KbRef) -> Option<fire_types::Untested> {
        self.release.untested(artifact.as_str())
    }

    fn pin(&self, artifact: &KbRef) -> Option<PinFacts> {
        let pin = &self.release.artifact(artifact.as_str())?.pin;
        let mut hosts: Vec<String> = Vec::new();
        for host in pin.urls.iter().filter_map(|url| host_of(url)) {
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        }
        Some(PinFacts {
            bytes: pin.bytes,
            licence: pin.licence.clone(),
            hosts,
            // As the pin states them, absence included: a pin that does not say whether its
            // licence has to be accepted has not said that it need not be.
            requires_acceptance: pin.requires_acceptance,
            gated: pin.gated,
            // A pin a file found on this machine is, is adopted and not downloaded: the review
            // asks none of a download's consents for it, as its action does not (D-F05-46).
            download: Some(self.with_facts(|facts| {
                let computed = download_facts(pin, self.release, facts);
                match self.adopted(artifact) {
                    Some(found) => fire_recipe::found_facts(computed, &found),
                    None => computed,
                }
            })),
        })
    }
}

impl Site<'_> {
    /// The catalog, judged for this machine: the estimator's answer to the question a run asks.
    ///
    /// What the command plans from and what a view of the catalog shows are this one call, so
    /// they cannot rank differently (D-F09-36). It needs no run and takes no lock.
    pub fn ranking(
        &self,
        intent: fire_types::Intent,
        slot: fire_types::kb::Slot,
        constraints: &crate::validate::Constraints,
    ) -> Ranking {
        Planner::rank(
            self,
            &crate::ranking::rank_request(self, intent, slot, constraints),
        )
    }
}

impl Site<'_> {
    /// The estimator's answer over this reading with `calibration` in the place of the one the
    /// site was made with — taken only when it is this machine's, as [`Site::calibrated`] takes
    /// one.
    fn rank_with(
        &self,
        request: &RankRequest,
        calibration: Option<&fire_types::calibration::Calibration>,
    ) -> Ranking {
        // The estimator gathers what it reads from the release and the probe's own facts, and
        // answers; nothing about the answer is changed here.
        let mut inputs =
            fire_estimate::Inputs::from_release(self.release, &self.catalog, &self.probed)
                .with_device(self.device.clone())
                .with_untested(&self.untested);
        if let Some(calibration) =
            calibration.filter(|found| found.is_for(&self.profile.profile_hash))
        {
            inputs = inputs.with_calibration(calibration.clone());
        }
        fire_estimate::rank(&inputs, request)
    }

    /// The same reading, ranking with the machine's calibration as it is **now** — the one on
    /// disk when a run's re-estimate asks (spec F09, D-F09-161) — and not the one the command
    /// read when it started. Everything else is the site's.
    pub fn recalibrated(
        &self,
        calibration: Option<fire_types::calibration::Calibration>,
    ) -> Recalibrated<'_> {
        Recalibrated {
            site: self,
            calibration,
        }
    }
}

/// A site that ranks with another calibration of the machine (spec F09, D-F09-161).
pub struct Recalibrated<'s> {
    site: &'s Site<'s>,
    calibration: Option<fire_types::calibration::Calibration>,
}

impl Planner for Recalibrated<'_> {
    fn rank(&self, request: &RankRequest) -> Ranking {
        self.site.rank_with(request, self.calibration.as_ref())
    }

    fn disk(&self, artifact: &KbRef) -> Option<DiskPlan> {
        Planner::disk(self.site, artifact)
    }
}

impl Planner for Site<'_> {
    fn rank(&self, request: &RankRequest) -> Ranking {
        self.rank_with(request, self.calibration.as_ref())
    }

    fn disk(&self, artifact: &KbRef) -> Option<DiskPlan> {
        let file = self
            .catalog
            .entries
            .iter()
            .chain(&self.untested.entries)
            .find_map(|entry| entry.artifact(artifact.as_str()))?;
        // An error here is a file whose size the release does not state, which the ranking keeps
        // out of every plan with that reason. A pin a file found on this machine is, is adopted:
        // no download, and a copy's bytes once (spec F05, D-F05-46).
        // A folder build's files are found one by one.
        let found = |id: &KbRef| self.adopted(id).map(|found| found.link);
        let any = found(artifact).is_some()
            || file
                .folder
                .iter()
                .any(|part| found(&part.artifact).is_some());
        if any {
            fire_store::adoption_disk_plan(
                file,
                &self.profile.storage,
                self.thresholds.as_ref(),
                &found,
            )
        } else {
            fire_store::disk_plan(file, &self.profile.storage, self.thresholds.as_ref())
        }
        .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_is_what_stands_between_the_scheme_and_the_path() {
        assert_eq!(
            host_of("https://example.org/releases/b1/file.bin").as_deref(),
            Some("example.org")
        );
        assert_eq!(
            host_of("https://user@example.org:8443/x?y#z").as_deref(),
            Some("example.org:8443")
        );
        assert_eq!(host_of("not an address"), None);
        assert_eq!(host_of("https:///nothing"), None);
    }
}

#[cfg(test)]
mod thread_tests {
    use super::*;

    fn cores(
        performance: Option<u32>,
        physical: Option<u32>,
        logical: u32,
    ) -> fire_types::CpuCores {
        fire_types::CpuCores {
            performance,
            physical,
            logical,
            ..fire_types::CpuCores::default()
        }
    }

    #[test]
    fn the_thread_options_are_one_fewer_then_the_physical_counts_then_the_logical_ones() {
        // This machine: four cores of one kind, no second thread per core, planned at four.
        assert_eq!(
            thread_options(&cores(None, Some(4), 4), Some(4)),
            Some(vec![3, 4])
        );
        // Two kinds of core and a second thread per core: one fewer than the plan's six, the
        // fast cores, every core, then every logical processor.
        assert_eq!(
            thread_options(&cores(Some(6), Some(10), 16), Some(6)),
            Some(vec![5, 6, 10, 16])
        );
        // One core planned at one: nothing below one is offered.
        assert_eq!(
            thread_options(&cores(None, Some(1), 1), Some(1)),
            Some(vec![1])
        );
        // No plan value and no physical count: the logical processors alone.
        assert_eq!(thread_options(&cores(None, None, 8), None), Some(vec![8]));
        // The older list is as it was.
        assert_eq!(
            physical_core_options(&cores(Some(6), Some(10), 16)),
            Some(vec![6, 10])
        );
    }
}
