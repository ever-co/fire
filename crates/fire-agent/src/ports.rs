// SPDX-License-Identifier: Apache-2.0
//! The machine's whole world (spec F09, D-F09-4).
//!
//! Besides the brain (F07's trait) and the run's files, the machine reads knowledge and asks a
//! user. That is all of it. None of these can change the machine Fire runs on: there is no port
//! here for a download, a step, a process or a setting, so the machine has nothing to call that
//! could perform one.

use fire_brain::{KnowledgeError, PromptTemplate, Snippet};
use fire_types::action::{Action, ActionPreview, Alternatives, DownloadFacts, ParamValue};
use fire_types::kb::{Backend, Slot};
use fire_types::service::MemoryClaim;
use fire_types::{DiskPlan, KbRef, PlanStep, RankRequest, RankedCandidate, Ranking, RunState};

use crate::question::{Card, CardOption, Reply};
use crate::violation::ViolationCode;

/// One of the knowledge base's prepared questions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedQuestion {
    /// The question's identifier.
    pub id: String,
    /// The question, as the knowledge base words it.
    pub text: String,
    /// The answers it declares.
    pub options: Vec<CardOption>,
}

/// One of the knowledge base's prepared reasons for abstaining.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedReason {
    /// The reason's identifier.
    pub id: String,
    /// The reason, as the knowledge base words it.
    pub text: String,
}

/// Something on this machine that stands in the way of one of an engine's recipes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocker {
    /// Whether a precondition does not hold or a conflict does.
    pub code: ViolationCode,
    /// The recipe it belongs to.
    pub recipe: String,
    /// One sentence saying which condition, over which facts.
    pub detail: String,
}

/// What one slot's choice is served with: what its engine's recipes are resolved for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Serving {
    /// The slot.
    pub slot: String,
    /// The engine.
    pub engine: KbRef,
    /// The model, as the catalog names it.
    pub model: KbRef,
    /// The model's file, by its pin's id.
    pub artifact: KbRef,
    /// What the plan's memory rests on, and so what the engine is started with: the context
    /// one sequence is served with and the number of sequences, as the memory plan states
    /// them (spec F06, D-F06-26). One that is absent is not stated, and a recipe that reads
    /// it is refused.
    pub serve: fire_types::ServeFacts,
    /// What the plan says the slot's instance will hold, per device. Absent: the plan states
    /// no memory; it is never a claim of nought.
    pub claim: Option<MemoryClaim>,
    /// Whether the engine's own recipes — the ones that are run once however many slots it
    /// serves — are part of what is asked for. False for the second slot of one engine.
    pub with_engine: bool,
    /// The number the first action gets: a plan's actions are numbered through, from 1.
    pub first: u32,
    /// Values a declared `retry` gave, by recipe and parameter (spec F04, D-F04-67). Empty: no
    /// retry changed anything, and the list is the approved one.
    pub retried: Retried,
}

/// Values declared retries gave, by the recipe they are parameters of, then by name.
pub type Retried =
    std::collections::BTreeMap<KbRef, std::collections::BTreeMap<String, ParamValue>>;

/// What may follow the failure of one action (spec F04, D-F04-29): the recipe's declared
/// alternatives narrowed to what holds on this machine, and for each `retry` that changes a
/// parameter, the value before and after.
#[derive(Debug, Clone, PartialEq)]
pub struct AfterFailure {
    /// The recipe the failed step is of.
    pub recipe: KbRef,
    /// The alternatives, the default among them.
    pub alternatives: Alternatives,
    /// What each eligible `retry` with a change does, by the alternative's id.
    pub changes: Vec<RetryChange>,
}

/// The one parameter a declared `retry` changes, and how.
#[derive(Debug, Clone, PartialEq)]
pub struct RetryChange {
    /// The alternative's id.
    pub alt: String,
    /// The parameter.
    pub param: String,
    /// Its value when the step failed.
    pub before: ParamValue,
    /// Its value when the step is run again.
    pub after: ParamValue,
}

impl Serving {
    /// What `ranked` would be served with for `slot` as the only choice of a plan: its
    /// engine's own recipes included, its actions numbered from one.
    pub fn of(slot: &str, ranked: &RankedCandidate) -> Self {
        Self {
            slot: slot.to_owned(),
            engine: ranked.candidate.engine.clone(),
            model: ranked.candidate.model.clone(),
            artifact: ranked.candidate.artifact.clone(),
            serve: ranked.memory.serve_facts(),
            claim: ranked.memory.claim(),
            with_engine: true,
            first: 1,
            retried: Retried::new(),
        }
    }
}

/// What the release's recipes make of one choice on this machine.
///
/// The steps and the actions are data: each recipe read, the variant the machine selects, and
/// the actions it resolves to (spec F09, D-F09-44). Nothing in this crate can carry one out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EngineSteps {
    /// The steps, in the order they would run: one per recipe, and the built-in that stores
    /// the model. `n` is assigned when the plan is built. Empty when something stands in the
    /// way: half a list is not a list.
    pub steps: Vec<PlanStep>,
    /// The actions the steps resolve to, in order, numbered from the number that was asked
    /// for. Empty: the engine has no recipe, or something stands in the way.
    pub actions: Vec<Action>,
    /// What a person is shown of each action, derived from the action itself.
    pub preview: Vec<ActionPreview>,
    /// What stands in the way of them.
    pub blockers: Vec<Blocker>,
    /// The variant of the engine's install recipe for this machine, when it has one.
    pub variant: Option<String>,
    /// The values each recipe's parameters were resolved to, by the recipe's id: what the
    /// helper resolves an elevated action from again (spec F09, D-F09-77).
    pub bindings: std::collections::BTreeMap<KbRef, Vec<fire_types::action::Binding>>,
    /// The variants a failed step may switch to without a new review, each with its own list
    /// numbered from 1 (spec F04, D-F04-133). Empty: no recipe declares one that is listed.
    pub alternates: Vec<fire_types::Alternate>,
    /// Each declared switch to another variant that is not listed, in a sentence that says why:
    /// a run that chooses it goes back to its review.
    pub unlisted: Vec<String>,
}

/// What a tuning of one slot can vary (spec F06, D-F06-41): the knobs of the release's tuning
/// article for the slot's engine that are parameters of the recipe that registers the slot's
/// instance, each with the values to try, and what the article states of the time box and the
/// stop rule. Nothing in it is Fire's own: a knob, a value and a figure are the release's, or
/// computed from the machine as the article names them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TuningSpace {
    /// The tuning article. Absent: the release has none for the engine that applies here.
    pub article: Option<KbRef>,
    /// The recipe whose parameters the knobs are: the one whose step registers the slot's
    /// instance. Absent: no recipe of the slot registers one.
    pub recipe: Option<KbRef>,
    /// The knobs that can be tried, in the article's order.
    pub knobs: Vec<Knob>,
    /// The article's knobs that cannot be tried, each with the code of why.
    pub left_out: Vec<(String, String)>,
    /// Values of a knob that changes memory with no factor for them, not tried (spec F06,
    /// D-F06-106): the knob and the value.
    pub dropped: Vec<(String, serde_json::Value)>,
    /// The article's own time box, in seconds. Absent: it states none.
    pub budget_seconds: Option<u64>,
    /// The article's own stop rule, in per cent. Absent: it states none.
    pub stop_gain_below_percent: Option<f64>,
}

impl TuningSpace {
    /// A SHA-256 over what this space tries (spec F06, D-F06-110): the article, the recipe,
    /// the stop rule `stop`, and every knob with its values, its answer, its memory and its
    /// check, in order. A new knob, value or check is another digest, and so another key.
    pub fn digest(&self, stop: Option<f64>) -> String {
        let knobs: Vec<serde_json::Value> = self
            .knobs
            .iter()
            .map(|knob| {
                serde_json::json!({
                    "name": knob.name,
                    "values": knob.values,
                    "answer": knob.answer,
                    "memory": knob.memory,
                    "check": knob.check,
                })
            })
            .collect();
        let space = serde_json::json!({
            "article": self.article,
            "recipe": self.recipe,
            "stop": stop,
            "knobs": knobs,
        });
        fire_kb::verify::sha256_hex(space.to_string().as_bytes())
    }
}

/// One knob a tuning varies: a parameter of the recipe, and its values (spec F06, D-F06-41,
/// D-F06-105).
#[derive(Debug, Clone, PartialEq)]
pub struct Knob {
    /// The knob's id, which is the parameter's name.
    pub name: String,
    /// The values to try: the plan's own first, then every other value the article states
    /// that the parameter takes, once each, in the article's order.
    pub values: Vec<ParamValue>,
    /// Whether its values leave the answer as it is. A knob that does not say is read as
    /// `same`, as the release's knobs were before it could.
    pub answer: fire_types::tuning::Answer,
    /// What its values do to the terms the plan counts. Empty: nothing the plan counts.
    pub memory: Vec<fire_types::tuning::TermScale>,
    /// The requests a configuration with the knob off its base must answer as stated before
    /// it is measured (D-F06-109). Empty for a knob that leaves the answer as it is.
    pub check: Vec<fire_types::service::ServiceProbe>,
}

/// What a tuning's `when` is asked of the plan's choice besides the machine and the serve facts
/// (spec F06, D-F06-105): the facts `plan.intent`, `plan.backend` and `plan.placement`. The
/// model's own (`plan.moe`) the reading finds in the catalog.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chosen {
    /// The intent the plan was made for.
    pub intent: Option<fire_types::Intent>,
    /// The candidate's backend.
    pub backend: Option<Backend>,
    /// How its memory is placed.
    pub placement: Option<fire_types::estimate::PlacementKind>,
}

impl Chosen {
    /// What a ranked candidate chosen under `intent` says.
    pub fn of(ranked: &RankedCandidate, intent: fire_types::Intent) -> Self {
        Self {
            intent: Some(intent),
            backend: ranked.candidate.backend,
            placement: Some(ranked.memory.placement),
        }
    }
}

/// What a pin of the release says about one download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinFacts {
    /// The size in bytes.
    pub bytes: u64,
    /// The licence, as the pin words it.
    pub licence: String,
    /// The hosts the pin's addresses name.
    pub hosts: Vec<String>,
    /// Whether the user has to accept a licence before the download. Absent when the pin does
    /// not say, which is not "no": the knowledge base's schema gives the field no default, so
    /// nothing may decide either way for it (D-F09-40).
    pub requires_acceptance: Option<bool>,
    /// Whether the host hands the file only to an account that accepted the publisher's terms.
    /// Absent when the pin does not say, which is not "no".
    pub gated: Option<bool>,
    /// The consent the download needs and what is not known about it, as
    /// `fire_recipe::download_facts` computes them for this machine: the same function the
    /// executor's consent check reads. Absent: whoever read the pin computed none.
    pub download: Option<DownloadFacts>,
}

/// What the machine reads of a verified release. Every method is a read.
pub trait Knowledge {
    /// The number of the release this is.
    fn release(&self) -> u64;

    /// The class the plan is made at (spec F09, D-F09-75), which the review states as its
    /// grant (D-F09-114). `None`: this reading does not say — a fake of a test — and the review
    /// states none.
    fn grant(&self) -> Option<fire_types::SafetyClass> {
        None
    }

    /// The prompt template for one state.
    fn prompt(&self, state: RunState) -> Result<PromptTemplate, KnowledgeError>;

    /// What may follow the failure of the step `failed` of a recipe `serving` resolved, after
    /// `retries` retries of it (spec F04, D-F04-29). `None`: the step is no step of a recipe —
    /// a built-in — or the recipe cannot be read again, and the one thing that can follow is
    /// stopping.
    fn after_failure(
        &self,
        serving: &Serving,
        failed: &fire_types::StepRef,
        retries: u32,
    ) -> Option<AfterFailure> {
        let _ = (serving, failed, retries);
        None
    }

    /// The snippets a first call for a slot carries, already narrowed to the articles that apply
    /// to this machine. Advice for the brain, and nothing the machine reads itself.
    fn briefing(&self, slot: &str) -> Vec<Snippet>;

    /// The snippets for a brain's own search, narrowed the same way.
    fn search(&self, query: &str, k: u8) -> Vec<Snippet>;

    /// The prepared questions.
    fn questions(&self) -> Vec<PreparedQuestion>;

    /// The prepared reasons.
    fn reasons(&self) -> Vec<PreparedReason>;

    /// The engines whose article is offered for the slot and applies to this machine: stage one
    /// of the knowledge base's own filter, over frontmatter alone.
    fn usable_engines(&self, slot: Slot) -> Vec<KbRef>;

    /// The first rule of the release's residency policy that holds on this machine (spec F09,
    /// D-F09-95). `None`: the release carries no residency policy this Fire reads, or no rule
    /// holds, and the plan falls back to `text` resident and every other slot on demand.
    fn residency_rule(&self) -> Option<crate::residency::HeldRule> {
        None
    }

    /// The backend an engine would run with on this machine's best device, when the release and
    /// the probe together say one. The estimator matches a candidate's prior rows by it, so a
    /// card whose backend is not stated gets no speed even where the table has a row for it.
    fn backend(&self, engine: &KbRef) -> Option<Backend>;

    /// The steps and the actions the release's recipes give for one choice on this machine.
    fn steps(&self, serving: &Serving) -> EngineSteps;

    /// The actions of the variant a declared `switch_variant` alternative `alt` of the step
    /// `step` of `recipe` switches to, resolved again as the plan resolved its alternates — the
    /// same selection of the recipe, the same values — numbered from `first` (spec F04,
    /// D-F04-133). `None`: it is not one the plan could list. The default lists none.
    fn switched(
        &self,
        serving: &Serving,
        recipe: &KbRef,
        (step, alt): (&str, &str),
        first: u32,
    ) -> Option<Vec<Action>> {
        let _ = (serving, recipe, step, alt, first);
        None
    }

    /// What a tuning of one choice can vary on this machine (spec F06, D-F06-41), with nothing
    /// known of the choice beyond `serving`: a knob whose `when` asks of it is left out.
    fn tuning(&self, serving: &Serving) -> TuningSpace {
        self.tuning_of(serving, &Chosen::default())
    }

    /// What a tuning of one choice can vary on this machine (spec F06, D-F06-41, D-F06-106),
    /// a knob's `when` asked of `chosen` too. The default knows no tuning article, so nothing
    /// is tuned.
    fn tuning_of(&self, serving: &Serving, chosen: &Chosen) -> TuningSpace {
        let _ = (serving, chosen);
        TuningSpace::default()
    }

    /// What the release's pin says about one download. `None` when it has no such pin.
    fn pin(&self, artifact: &KbRef) -> Option<PinFacts>;

    /// What a document shows of a build of a model nobody has run that a person took (spec
    /// F09, D-F09-142): where it is from and its licence as the tier states it. `None`: the
    /// artifact is no such build. The default knows none.
    fn untested(&self, artifact: &KbRef) -> Option<fire_types::Untested> {
        let _ = artifact;
        None
    }
}

/// The catalog and the estimator, behind the two questions the machine asks of them (F05, F06).
/// Both answers are arithmetic over the release and the profile the planner was built with.
pub trait Planner {
    /// Every candidate for one slot, ranked or kept out, with the reason.
    fn rank(&self, request: &RankRequest) -> Ranking;

    /// What fetching one model file would cost against this machine's volumes. `None` when the
    /// catalog holds no such file.
    fn disk(&self, artifact: &KbRef) -> Option<DiskPlan>;
}

/// Who answers a question card.
pub trait User {
    /// The identifier of one option of the card, or [`Reply::NoOne`].
    fn answer(&mut self, card: &Card) -> Reply;
}

/// Nobody: every card goes unanswered.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoUser;

impl User for NoUser {
    fn answer(&mut self, _card: &Card) -> Reply {
        Reply::NoOne
    }
}

/// Whether a run waits for a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attendance {
    /// Somebody is there, or will be: an unanswered question and an unreachable brain make the
    /// run wait.
    Attended,
    /// Nobody will come: an unanswered question is recorded and the run goes on down the ladder,
    /// and an unreachable brain is replaced by the one with no model (D-F09-14).
    Unattended,
}
