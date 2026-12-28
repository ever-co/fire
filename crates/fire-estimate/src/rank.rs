// SPDX-License-Identifier: Apache-2.0
//! The ranking (spec F06, D-F06-18 to D-F06-25).
//!
//! Every candidate the catalog offers for the slot is judged by every hard filter and ends up in
//! one of two lists: ranked, or kept out with every reason that applied. Then the ones that
//! passed are ordered — by how close the intents their entry suggests are to the one asked for,
//! then by a weighted geometric mean of the terms every one of them has.
//!
//! The intent decides through the policy alone: there is no branch here on an intent's name, a
//! model's, an engine's or a quantisation's.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use fire_kb::{Context, FactValue, Facts, JsonFacts, evaluate, rate_best_device};
use fire_store::for_slot;
use fire_types::calibration::Calibration;
use fire_types::kb::{
    ArticleStatus, ArtifactTrust, Backend, FactPath, IntentPolicy, IntentsPolicy, LicenceUi,
    ModelEntry, QualityEntry, QualityPolicy, Restriction, Slot, SlotPolicy, WorkloadPolicy,
};
use fire_types::{
    Candidate, CatalogArtifact, CatalogEntry, EvidenceLevel, FilteredCandidate, KbRef, MemoryPlan,
    PlacementKind, QualityReading, RankRequest, RankedCandidate, Ranking, Reason, ReasonCode,
    SlotEstimate, SpeedEstimate, SpeedRange, Utility, UtilityTerm,
};

use crate::budget::{Budgets, budgets_on};
use crate::buffers::{EngineBuffers, Engines, with_observed};
use crate::facts::{CandidateView, candidate_facts};
use crate::inputs::Inputs;
use crate::ladder::{FloorVerdict, judge_floor, quant_ladder};
use crate::memory::{ContextRule, label_fill, plan_held, plan_transformer, working_set};
use crate::slot::{Memory, SlotCost, cost_of};
use crate::speed::{PlannedAt, estimate_figure, estimate_speed};
use crate::text::{gib, place};

/// What the catalogue left out of the slot, as the ranking says it (spec F03, D-F03-63): an
/// entry that does not read whose slot is this one or no word this Fire reads, and a build of a
/// model of this slot that does not read.
fn left_out_of(catalog: &fire_types::Catalog, slot: Slot) -> Vec<Reason> {
    catalog
        .problems
        .iter()
        .filter_map(|problem| {
            let code = match problem.code {
                fire_types::CatalogProblemCode::EntryUnreadable
                    if problem.slot.is_none_or(|of| of == slot) =>
                {
                    ReasonCode::EntryUnreadable
                }
                fire_types::CatalogProblemCode::BuildUnreadable if problem.slot == Some(slot) => {
                    ReasonCode::BuildUnreadable
                }
                _ => return None,
            };
            Some(Reason::new(code, problem.detail.clone()))
        })
        .collect()
}

/// A build of the tier that no engine of the release serves is kept out for that, whatever else
/// could or could not be judged of it (spec F09, D-F09-147).
fn no_engine(candidate: &Candidate) -> Option<Reason> {
    (candidate.engine.as_str() == fire_types::candidate::NO_ENGINE).then(|| {
        Reason::new(
            ReasonCode::EngineNotUsable,
            format!(
                "The build is of the format `{}`, and this release has no engine that serves it                  on this machine: nothing is set up for it.",
                candidate.format.as_str()
            ),
        )
    })
}

/// Ranks the catalog's candidates for one slot and one intent on one machine.
///
/// The answer accounts for every candidate: each is in [`Ranking::ranked`] or in
/// [`Ranking::filtered`], and a filtered one lists every reason that applied, with its memory
/// plan and its speed estimate when the planner and the estimator got that far.
pub fn rank(inputs: &Inputs<'_>, request: &RankRequest) -> Ranking {
    let mut problems = inputs.problems.clone();
    problems.extend(left_out_of(inputs.catalog, request.slot));

    let intent = match &inputs.intents {
        None => None,
        Some(policy) => {
            let found = policy.intent(request.intent);
            if found.is_none() {
                problems.push(Reason::new(
                    ReasonCode::IntentNotInPolicy,
                    format!(
                        "The intents policy of this release defines nothing for `{}`, so nothing \
                         can be ranked for it.",
                        request.intent.as_str()
                    ),
                ));
            }
            found
        }
    };

    let workload = Workload::resolve(inputs.intents.as_ref(), request);
    if let Workload::Unknown(named) = &workload {
        problems.push(Reason::new(
            ReasonCode::WorkloadNotInPolicy,
            unknown_workload(named, inputs.intents.as_ref()),
        ));
    }
    let slot_policy = slot_policy_of(intent, request.slot, &mut problems);
    let task = request
        .task
        .clone()
        .or_else(|| slot_policy.and_then(|policy| policy.task.clone()))
        .or_else(|| workload.task(request, intent));

    let scene = Scene::new(inputs, request, intent, &workload, slot_policy);
    if let Some(intent) = intent
        && scene.ladder.is_none()
        && !intent.quant_floors.is_empty()
    {
        problems.push(Reason::new(
            ReasonCode::QuantLadderMissing,
            "The intents policy of this release sets quantisation floors and carries no order of \
             labels to read them against, so no file can be judged against a floor that is not \
             its own label.",
        ));
    }

    let mut filtered = Vec::new();
    let mut candidates = 0_usize;
    let passed = judged(
        &scene,
        for_slot(inputs.catalog, request.slot),
        |id| {
            request
                .model
                .as_ref()
                .is_none_or(|only| only.as_str() == id)
        },
        (&mut candidates, &mut filtered),
    );
    // A model nobody has run is judged only where the request asks, and never before a curated
    // one (spec F06, D-F06-100; F09, D-F09-142).
    let untested = match inputs.untested {
        Some(catalog) if !request.untested.is_none() => judged(
            &scene,
            for_slot(catalog, request.slot),
            |id| {
                request.untested.admits(id)
                    && request
                        .model
                        .as_ref()
                        .is_none_or(|only| only.as_str() == id)
            },
            (&mut candidates, &mut filtered),
        ),
        _ => Vec::new(),
    };
    if candidates == 0 {
        problems.push(no_candidates(request));
    }

    let ranked = match (intent, &inputs.intents) {
        (Some(intent), Some(policy)) => ordered(
            (passed, untested),
            &Asked {
                intent,
                policy,
                request,
                task: task.as_deref(),
                slot: slot_policy,
            },
            &mut problems,
        ),
        // Nothing passes without the intent's numbers, so there is nothing to order.
        _ => Vec::new(),
    };

    Ranking {
        intent: request.intent,
        slot: request.slot,
        workload: workload.id().map(str::to_owned),
        task,
        ranked,
        filtered,
        problems,
    }
}

/// Judges each file of each entry with each engine that loads it, for the entries `asked` keeps:
/// what passes is returned, what is kept out joins `filtered`, and each judgement is counted.
fn judged<'e>(
    scene: &Scene<'_>,
    entries: impl Iterator<Item = &'e CatalogEntry>,
    asked: impl Fn(&str) -> bool,
    (candidates, filtered): (&mut usize, &mut Vec<FilteredCandidate>),
) -> Vec<Kept<'e>> {
    let mut passed = Vec::new();
    // A build of the tier that no engine of the release serves is judged all the same, and kept
    // out for that (spec F09, D-F09-147): a person who named it sees why it is not offered.
    let nobody = [KbRef(fire_types::candidate::NO_ENGINE.to_owned())];
    for entry in entries.filter(|entry| asked(entry.model.id.as_str())) {
        let untested = fire_types::is_untested_model(&entry.model.id);
        for file in &entry.artifacts {
            let engines: &[KbRef] = if untested && file.engines.is_empty() {
                &nobody
            } else {
                &file.engines
            };
            for engine in engines {
                *candidates += 1;
                match scene.judge(entry, file, engine) {
                    Verdict::Passed(kept) => passed.push(*kept),
                    Verdict::KeptOut(out) => filtered.push(*out),
                }
            }
        }
    }
    passed
}

/// The curated candidates in order, then the models nobody has run in order among themselves:
/// a curated candidate's place and score are what they are without the tier (D-F06-100). What
/// the second ordering found that the first did not is said once.
fn ordered(
    (curated, untested): (Vec<Kept<'_>>, Vec<Kept<'_>>),
    asked: &Asked<'_>,
    problems: &mut Vec<Reason>,
) -> Vec<RankedCandidate> {
    let mut ranked = order(curated, asked, problems);
    let mut theirs = Vec::new();
    // Numbered after the last curated candidate, never from one: a rank of 1 on a model nobody
    // has run would read as advice (spec F13, D-F13-99).
    let after = u32::try_from(ranked.len()).unwrap_or(u32::MAX);
    ranked.extend(
        order(untested, asked, &mut theirs)
            .into_iter()
            .map(|mut kept| {
                kept.rank = kept.rank.saturating_add(after);
                kept
            }),
    );
    for problem in theirs {
        if !problems.iter().any(|held| held.code == problem.code) {
            problems.push(problem);
        }
    }
    ranked
}

/// The ranking's problem when the catalog offers nothing for the slot (or the model asked for).
fn no_candidates(request: &RankRequest) -> Reason {
    Reason::new(
        ReasonCode::NoCandidates,
        match &request.model {
            Some(model) => format!(
                "The catalog of this release has no `{model}` for the `{}` slot.",
                request.slot
            ),
            None => format!(
                "The catalog of this release has no model for the `{}` slot.",
                request.slot
            ),
        },
    )
}

/// A slot other than text has its own floor, cap and task in each intent (D-F06-70): the
/// intent's, or none, which the ranking says once.
fn slot_policy_of<'a>(
    intent: Option<&'a IntentPolicy>,
    slot: Slot,
    problems: &mut Vec<Reason>,
) -> Option<&'a SlotPolicy> {
    let intent = intent?;
    let found = intent.slots.get(&slot);
    if slot != Slot::Text && found.is_none() {
        problems.push(Reason::new(
            ReasonCode::SlotPolicyNotStated,
            format!(
                "The intents policy of this release states no floor, cap or task of `{slot}` for \
                 `{}`, so its candidates are ranked with none.",
                intent.id.as_str()
            ),
        ));
    }
    found
}

/// The workload a ranking is for (spec F06, D-F06-44).
enum Workload<'a> {
    /// The release defines none, and none was named: no floor and no task from one.
    None,
    /// The one named, or the release's default.
    Known(&'a WorkloadPolicy),
    /// A name the release does not define.
    Unknown(String),
}

impl<'a> Workload<'a> {
    fn resolve(policy: Option<&'a IntentsPolicy>, request: &RankRequest) -> Self {
        match (&request.workload, policy) {
            (Some(named), Some(policy)) => policy
                .workload(named)
                .map_or_else(|| Self::Unknown(named.clone()), Self::Known),
            (Some(named), None) => Self::Unknown(named.clone()),
            // The default of the slot ranked: a workload states its slot, `text` when it states
            // none (D-F09-94; the knowledge base's D-K07-27).
            (None, Some(policy)) => policy
                .workloads
                .iter()
                .find(|found| found.default && found.slot.unwrap_or(Slot::Text) == request.slot)
                .map_or(Self::None, Self::Known),
            (None, None) => Self::None,
        }
    }

    /// The task quality is judged for: the caller's, else the workload's where the intent asks for
    /// it (D-F06-44). An intent that does not ask keeps the caller's, which a run never states.
    fn task(&self, request: &RankRequest, intent: Option<&IntentPolicy>) -> Option<String> {
        request.task.clone().or_else(|| {
            intent
                .filter(|intent| intent.quality_by_task)
                .and_then(|_| self.policy())
                .and_then(|found| found.task.clone())
        })
    }

    const fn policy(&self) -> Option<&'a WorkloadPolicy> {
        match self {
            Self::Known(found) => Some(found),
            Self::None | Self::Unknown(_) => None,
        }
    }

    fn id(&self) -> Option<&str> {
        match self {
            Self::None => None,
            Self::Known(found) => Some(&found.id),
            Self::Unknown(named) => Some(named),
        }
    }
}

/// The sentence for a workload the release does not define, naming the ones it does.
fn unknown_workload(named: &str, policy: Option<&IntentsPolicy>) -> String {
    let defined: Vec<&str> = policy
        .map(|policy| {
            policy
                .workloads
                .iter()
                .map(|found| found.id.as_str())
                .collect()
        })
        .unwrap_or_default();
    if defined.is_empty() {
        format!("This release defines no workloads, so nothing can be ranked for `{named}`.")
    } else {
        format!(
            "This release defines no workload `{named}` (it defines `{}`), so nothing can be \
             ranked for it.",
            defined.join("`, `")
        )
    }
}

// ── judging one candidate ────────────────────────────────────────────────────

/// A candidate that passed every filter, with what the ordering needs of its entry.
struct Kept<'a> {
    candidate: Candidate,
    entry: &'a ModelEntry,
    memory: MemoryPlan,
    /// The generation speed, for `text`.
    speed: Option<SpeedEstimate>,
    /// The slot's own figure, for any other slot.
    estimate: Option<SlotEstimate>,
    notes: Vec<Reason>,
}

impl Kept<'_> {
    /// The figure the speed term is made of, turned so that more is better (D-F06-70): the
    /// generation speed, a rate as it is, or the reciprocal of a time. At most the cap, where the
    /// intent states one in the figure's own unit and direction.
    fn speed_term(&self, asked: &Asked<'_>) -> f64 {
        match (&self.speed, &self.estimate) {
            (Some(speed), _) => speed_term(speed.tg_tps.mid, asked.intent),
            (None, Some(estimate)) => {
                let cap = asked
                    .slot
                    .and_then(|policy| policy.speed_cap)
                    .filter(|cap| cap.is_finite() && *cap > 0.0);
                let figure = estimate.figure.mid;
                if estimate.metric.higher_is_better() {
                    cap.map_or(figure, |cap| figure.min(cap))
                } else {
                    1.0 / cap.map_or(figure, |cap| figure.max(cap))
                }
            }
            (None, None) => f64::NAN,
        }
    }
}

enum Verdict<'a> {
    Passed(Box<Kept<'a>>),
    KeptOut(Box<FilteredCandidate>),
}

/// What is the same for every candidate of one ranking.
struct Scene<'a> {
    inputs: &'a Inputs<'a>,
    request: &'a RankRequest,
    intent: Option<&'a IntentPolicy>,
    budgets: Option<Budgets>,
    /// The summary the class rules derived, as facts.
    summary: Option<JsonFacts>,
    /// The machine's facts with the best device bound, so that `gpus[best]` is that card.
    bound: Option<Box<dyn Facts + 'a>>,
    /// The release's order of quantisation labels.
    ladder: Option<&'a [String]>,
    /// The release's engine articles, for what each engine holds beyond a model's own memory.
    engines: Engines,
    /// The workload's floors (D-F06-47), when the ranking has a workload.
    workload: Option<&'a WorkloadPolicy>,
    /// The workload named and not defined: every candidate is kept out for it (D-F06-44).
    unknown_workload: Option<String>,
    /// The cost model of the slot ranked (D-F06-64).
    cost: SlotCost,
    /// The intent's floor, cap and task for the slot, where it is not `text` (D-F06-70).
    slot_policy: Option<&'a SlotPolicy>,
    /// The same ranking on the processor's own path, where the best device is another: what a
    /// candidate whose engine's build runs on the processor is judged in (D-F06-95). `None`: the
    /// processor is the device already, or the release names none to fall back to.
    processor: Option<Box<Scene<'a>>>,
}

/// The candidate, then the derived summary, then the machine: the first that carries a fact
/// answers. This is how a predicate of the knowledge base reads all three as one, the same way
/// the class rules read the machine.
struct Layered<'a> {
    plan: JsonFacts,
    summary: Option<&'a JsonFacts>,
    machine: &'a dyn Facts,
}

impl Facts for Layered<'_> {
    fn fact(&self, path: &FactPath) -> Option<FactValue> {
        self.plan
            .fact(path)
            .or_else(|| self.summary.and_then(|summary| summary.fact(path)))
            .or_else(|| self.machine.fact(path))
    }
}

impl<'a> Scene<'a> {
    fn new(
        inputs: &'a Inputs<'a>,
        request: &'a RankRequest,
        intent: Option<&'a IntentPolicy>,
        workload: &Workload<'a>,
        slot_policy: Option<&'a SlotPolicy>,
    ) -> Self {
        let mut scene = Self::on(
            inputs,
            request,
            (intent, workload, slot_policy),
            inputs.device.as_deref(),
        );
        // A build that runs on the processor is planned there whatever the best device is
        // (D-F06-95): in system memory, with the processor's margin and the processor's prior,
        // which is the class rules' own answer for their fallback device.
        let fallback = inputs
            .rules
            .and_then(|rules| rules.best_device.as_ref())
            .map(|best| best.fallback.as_str());
        let elsewhere = scene
            .budgets
            .as_ref()
            .is_some_and(|found| found.summary.best_device_id.as_deref() != fallback);
        if let Some(fallback) = fallback.filter(|_| elsewhere) {
            scene.processor = Some(Box::new(Self::on(
                inputs,
                request,
                (intent, workload, slot_policy),
                Some(fallback),
            )));
        }
        scene
    }

    /// The scene on one device: the class rules' best one, or the one named.
    fn on(
        inputs: &'a Inputs<'a>,
        request: &'a RankRequest,
        (intent, workload, slot_policy): (
            Option<&'a IntentPolicy>,
            &Workload<'a>,
            Option<&'a SlotPolicy>,
        ),
        device: Option<&str>,
    ) -> Self {
        // What the other slots of the plan hold is taken off each device first (D-F06-69).
        // The card table's figure for the device is laid over the rules' summary, where a prior
        // reads it (spec F03, D-F03-49).
        let budgets = inputs.rules.map(|rules| {
            let mut found = budgets_on(rules, inputs.profile, inputs.thresholds.as_ref(), device)
                .reserving(&request.reserved);
            rate_best_device(&mut found.summary, inputs.cards, inputs.profile);
            found
        });
        let summary = budgets.as_ref().map(|found| found.summary.as_facts());
        let bound = budgets
            .as_ref()
            .and_then(|found| found.summary.best_device_id.as_deref())
            .and_then(|device| inputs.profile.with_device(device));
        Self {
            inputs,
            request,
            intent,
            budgets,
            summary,
            bound,
            ladder: inputs.intents.as_ref().and_then(quant_ladder),
            engines: Engines::of(inputs.articles),
            workload: workload.policy(),
            unknown_workload: match workload {
                Workload::Unknown(named) => Some(named.clone()),
                Workload::None | Workload::Known(_) => None,
            },
            cost: cost_of(request.slot),
            slot_policy,
            processor: None,
        }
    }

    fn facts(&self, view: &CandidateView<'_>) -> Layered<'_> {
        Layered {
            plan: candidate_facts(view),
            summary: self.summary.as_ref(),
            machine: self.bound.as_deref().unwrap_or(self.inputs.profile),
        }
    }

    fn judge<'e>(
        &self,
        entry: &'e CatalogEntry,
        file: &CatalogArtifact,
        engine: &KbRef,
    ) -> Verdict<'e> {
        let backend = self.request.backends.get(engine).copied();
        match &self.processor {
            Some(processor) if backend == Some(Backend::Cpu) => {
                let mut verdict = processor.judge_here(entry, file, engine, backend);
                if let Verdict::Passed(kept) = &mut verdict {
                    kept.notes.insert(0, self.runs_on_processor(&entry.model));
                }
                verdict
            }
            _ => self.judge_here(entry, file, engine, backend),
        }
    }

    /// Judges one candidate on this scene's device.
    fn judge_here<'e>(
        &self,
        entry: &'e CatalogEntry,
        file: &CatalogArtifact,
        engine: &KbRef,
        backend: Option<Backend>,
    ) -> Verdict<'e> {
        let model = &entry.model;
        let candidate = Candidate {
            slot: model.slot,
            engine: engine.clone(),
            backend,
            model: KbRef(model.id.clone()),
            family: KbRef(model.family.clone()),
            artifact: file.artifact.clone(),
            format: file.format,
            quant: file.quant.clone(),
            bpw: file.bpw,
            size_class: model.size_class,
            trust: file.trust,
            weights_bytes: file.bytes,
        };
        let mut reasons = Vec::new();
        let mut notes = Vec::new();
        let mut memory = None;
        let mut speed = None;
        let mut estimate = None;

        let view = CandidateView {
            candidate: &candidate,
            request: self.request,
            moe: model.params.moe,
            placement: None,
        };

        if model.slot != self.request.slot {
            // The catalog's slot index gives only the slot asked for; a model of another slot
            // is not this ranking's to plan.
            reasons.push(Reason::new(
                ReasonCode::SlotNotPlanned,
                format!(
                    "`{}` is a `{}` model, and this ranking is for `{}`.",
                    model.id, model.slot, self.request.slot
                ),
            ));
        } else if let Some(named) = &self.unknown_workload {
            reasons.push(Reason::new(
                ReasonCode::WorkloadNotInPolicy,
                unknown_workload(named, self.inputs.intents.as_ref()),
            ));
        } else if let Some(intent) = self.intent {
            crate::untested::notes_of(model, &mut notes, &mut reasons);
            self.offered(model, &view, &mut reasons, &mut notes);
            self.engine(&candidate, &mut reasons);
            self.tools(model, &mut reasons);
            self.licence(entry, file, &mut reasons, &mut notes);
            self.known_issues(model, &view, &mut reasons);
            self.quant_floor(&candidate, intent, &mut reasons);
            memory = self.memory(model, &candidate, file, intent, &mut reasons);
            if let Some(plan) = &mut memory {
                // How full each device is, by the release's words (D-F06-94).
                label_fill(plan, self.inputs.thresholds.as_ref());
            }
            if let Some(plan) = &memory {
                notes.extend(plan.notes.iter().cloned());
                if model.slot == Slot::Text {
                    speed = self.speed(model, &candidate, plan, intent, &mut reasons, &mut notes);
                } else {
                    estimate = self.figure(model, &candidate, plan, &mut reasons, &mut notes);
                }
            }
        } else {
            // Without the intent's numbers a ranking would be Fire's own opinion.
            reasons.push(match &self.inputs.intents {
                Some(_) => Reason::new(
                    ReasonCode::IntentNotInPolicy,
                    format!(
                        "The intents policy defines nothing for `{}`.",
                        self.request.intent.as_str()
                    ),
                ),
                None => Reason::new(
                    ReasonCode::IntentsPolicyMissing,
                    "This release carries no intents policy that this Fire can read.",
                ),
            });
        }

        reasons.extend(no_engine(&candidate));
        let figured = speed.is_some() || estimate.is_some();
        match (reasons.is_empty() && figured, memory) {
            (true, Some(memory)) => Verdict::Passed(Box::new(Kept {
                candidate,
                entry: model,
                memory,
                speed,
                estimate,
                notes,
            })),
            (_, memory) => Verdict::KeptOut(Box::new(FilteredCandidate {
                candidate,
                reasons,
                memory,
                speed,
                estimate,
            })),
        }
    }

    /// The note of a candidate planned on the processor beside a better device (D-F06-95).
    fn runs_on_processor(&self, model: &ModelEntry) -> Reason {
        let best = self
            .budgets
            .as_ref()
            .and_then(|found| found.summary.best_device_id.as_deref())
            .unwrap_or("another device");
        Reason::new(
            ReasonCode::RunsOnProcessor,
            format!(
                "The build of the engine selected for this machine runs on the processor \
                 (`{}`), so `{}` is planned in main memory, with the processor's margin and \
                 prior, and runs on the processor although {best} is this machine's best device.",
                Backend::Cpu.as_str(),
                model.id
            ),
        )
    }

    fn offered(
        &self,
        model: &ModelEntry,
        view: &CandidateView<'_>,
        reasons: &mut Vec<Reason>,
        notes: &mut Vec<Reason>,
    ) {
        if !model.status.is_offered() {
            reasons.push(Reason::new(
                ReasonCode::StatusNotOffered,
                format!(
                    "`{}` is marked `{}` and is no longer offered{}.",
                    model.id,
                    model.status.as_str(),
                    model
                        .superseded_by
                        .as_ref()
                        .map(|next| format!("; `{next}` replaced it"))
                        .unwrap_or_default()
                ),
            ));
        } else if model.status == ArticleStatus::Experimental {
            notes.push(Reason::new(
                ReasonCode::Experimental,
                format!(
                    "`{}` is marked experimental: offered, and not yet proven.",
                    model.id
                ),
            ));
        }

        if let Some(applies) = &model.applies_to {
            let outcome = evaluate(applies, &self.facts(view), &Context::default());
            if !outcome.holds() {
                reasons.push(Reason::new(
                    ReasonCode::NotApplicable,
                    if outcome.unknown.is_empty() {
                        format!(
                            "The condition `{}` is offered under does not hold on this machine.",
                            model.id
                        )
                    } else {
                        format!(
                            "The condition `{}` is offered under reads `{}`, which this machine \
                             did not answer; a condition that cannot be checked does not apply.",
                            model.id,
                            outcome.unknown.join("`, `")
                        )
                    },
                ));
            }
        }
    }

    fn engine(&self, candidate: &Candidate, reasons: &mut Vec<Reason>) {
        // A build no engine serves is said once, by `judge`, whatever else was judged.
        if candidate.engine.as_str() == fire_types::candidate::NO_ENGINE {
            return;
        }
        if let Some(usable) = &self.request.engines
            && !usable.contains(&candidate.engine)
        {
            reasons.push(Reason::new(
                ReasonCode::EngineNotUsable,
                format!(
                    "The file is loaded by `{}`, which is not among the engines usable on this \
                     machine.",
                    candidate.engine
                ),
            ));
        }
    }

    /// The workload's need for tool calling (D-F06-47): an entry that does not state it does not
    /// meet it, because a condition that cannot be checked does not hold.
    fn tools(&self, model: &ModelEntry, reasons: &mut Vec<Reason>) {
        let Some(workload) = self.workload.filter(|found| found.requires_tools) else {
            return;
        };
        let stated = model.capabilities.as_ref().and_then(|found| found.tools);
        if stated == Some(true) {
            return;
        }
        reasons.push(Reason::new(
            ReasonCode::ToolsRequired,
            format!(
                "The `{}` workload needs a model that calls tools, and the entry of `{}` {}.",
                workload.id,
                model.id,
                if stated == Some(false) {
                    "says it does not"
                } else {
                    "does not say that it does"
                }
            ),
        ));
    }

    fn licence(
        &self,
        entry: &CatalogEntry,
        file: &CatalogArtifact,
        reasons: &mut Vec<Reason>,
        notes: &mut Vec<Reason>,
    ) {
        let model = &entry.model;
        if model.gated || file.gated == Some(true) {
            notes.push(Reason::new(
                ReasonCode::Gated,
                format!(
                    "The hub hands `{}` only to an account that accepted its publisher's terms.",
                    model.id
                ),
            ));
        }

        // A model nobody has run is offered only where the release's licences policy has a row
        // this Fire reads for its class, which says what step it asks (spec F05, D-F05-42):
        // whatever it restricts, one whose class has none is kept out.
        if fire_types::is_untested_model(&model.id) {
            let has_row = entry.licence_class.is_some_and(|class| {
                self.inputs
                    .licences
                    .as_ref()
                    .is_some_and(|policy| policy.classes.iter().any(|row| row.id == class))
            });
            if !has_row {
                reasons.push(Reason::new(
                    ReasonCode::LicenceClassUnknown,
                    format!(
                        "The licence of `{}` is of a class this release's licences policy has no \
                         row for that this Fire reads, so the step it asks is not known and it is \
                         not offered.",
                        model.id
                    ),
                ));
                return;
            }
        }
        let restriction = model.licence.restricted;
        if restriction == Restriction::None {
            return;
        }
        let class = self
            .inputs
            .licences
            .as_ref()
            .and_then(|policy| policy.class_of(restriction));
        let Some(class) = class else {
            // The release may say what the class requires in a word this Fire does not read
            // (spec F03, D-F03-53): the model is kept out either way, and the sentence says
            // which of the two it is.
            let unread = self
                .inputs
                .licences
                .as_ref()
                .and_then(|policy| policy.unread_class(restriction.as_str()));
            reasons.push(Reason::new(
                ReasonCode::LicenceClassUnknown,
                match unread {
                    _ if restriction == Restriction::Unknown => format!(
                        "The licence of `{}` restricts something this Fire has no word for: \
                         this release states it in a word of a newer knowledge base, so what it \
                         requires is not known and the model is not offered by this build.",
                        model.id
                    ),
                    Some(row) => format!(
                        "The licence of `{}` is `{restriction}`, and this Fire cannot read what \
                         this release's licences policy says that requires ({}), so it is not \
                         offered by this build.",
                        model.id, row.detail
                    ),
                    None => format!(
                        "The licence of `{}` is `{restriction}`, and this release's licences \
                         policy has no class that says what that requires.",
                        model.id
                    ),
                },
            ));
            return;
        };
        match class.ui {
            LicenceUi::None => {}
            LicenceUi::OffByDefault if !self.request.licence.enabled.contains(&restriction) => {
                reasons.push(Reason::new(
                    ReasonCode::LicenceNotEnabled,
                    format!(
                        "The licence of `{}` is `{restriction}`, which is offered only when it \
                         has been switched on: {}",
                        model.id, class.describe
                    ),
                ));
            }
            LicenceUi::Notice | LicenceUi::Accept | LicenceUi::OffByDefault => {
                notes.push(Reason::new(
                    ReasonCode::LicenceNeedsAcceptance,
                    format!(
                        "The licence of `{}` is `{restriction}`: {}",
                        model.id, class.describe
                    ),
                ));
            }
        }
    }

    fn known_issues(
        &self,
        model: &ModelEntry,
        view: &CandidateView<'_>,
        reasons: &mut Vec<Reason>,
    ) {
        for issue in &model.known_issues {
            let Some(article) = self
                .inputs
                .articles
                .iter()
                .find(|article| &article.id == issue)
            else {
                reasons.push(Reason::new(
                    ReasonCode::KnownIssueUnresolved,
                    format!(
                        "`{}` names the known issue `{issue}`, which this release does not \
                         carry, so whether it applies here cannot be judged.",
                        model.id
                    ),
                ));
                continue;
            };
            let applies = article.meta.applies_to.as_ref().is_none_or(|applies| {
                evaluate(applies, &self.facts(view), &Context::default()).holds()
            });
            if applies {
                reasons.push(Reason::new(
                    ReasonCode::KnownIssue,
                    format!(
                        "The known issue `{issue}` of `{}` applies to this machine: {}",
                        model.id, article.meta.title
                    ),
                ));
            }
        }
    }

    fn quant_floor(&self, candidate: &Candidate, intent: &IntentPolicy, reasons: &mut Vec<Reason>) {
        let Some(floor) = intent.quant_floors.get(&candidate.size_class) else {
            return;
        };
        let class = candidate.size_class;
        let label = candidate.quant.as_deref();
        // The floors are read against the ladder of quantisation labels, which a file of another
        // slot's engine — a whisper or a diffusion file — need not have: such a file without a
        // label is not judged against a floor; one with a label is (D-F06-81).
        if label.is_none() && candidate.slot != Slot::Text {
            return;
        }
        let named = label.unwrap_or_default();
        let (code, detail) = match judge_floor(self.ladder, label, floor) {
            FloorVerdict::AtOrAbove => return,
            FloorVerdict::Below => (
                ReasonCode::BelowQuantFloor,
                format!(
                    "For a `{class}` model this intent allows nothing below `{floor}`, and \
                     `{named}` stands below it on this release's ladder."
                ),
            ),
            FloorVerdict::NoLabel => (
                ReasonCode::QuantFloorUnresolved,
                format!(
                    "For a `{class}` model this intent sets the floor `{floor}`, and the file \
                     states no quantisation label to compare with it."
                ),
            ),
            FloorVerdict::NoLadder => (
                ReasonCode::QuantFloorUnresolved,
                format!(
                    "For a `{class}` model this intent sets the floor `{floor}`, and this \
                     release carries no order of labels to compare `{named}` with it."
                ),
            ),
            FloorVerdict::LabelNotOnLadder => (
                ReasonCode::QuantFloorUnresolved,
                format!(
                    "The file's label `{named}` is not on this release's ladder, which a valid \
                     knowledge base does not allow, so it cannot be compared with the floor \
                     `{floor}`."
                ),
            ),
            FloorVerdict::FloorNotOnLadder => (
                ReasonCode::QuantFloorUnresolved,
                format!(
                    "The floor `{floor}` this intent sets for a `{class}` model is not on this \
                     release's ladder, which a valid knowledge base does not allow, so `{named}` \
                     cannot be compared with it."
                ),
            ),
        };
        reasons.push(Reason::new(code, detail));
    }

    /// Only a stricter workload floor can be the reason an intent's candidate no longer fits.
    fn workload_floor(&self, intent: &IntentPolicy) -> Option<u64> {
        self.workload
            .and_then(|found| found.min_context)
            .filter(|floor| intent.min_context.is_none_or(|own| *floor > own))
    }

    fn memory(
        &self,
        model: &ModelEntry,
        candidate: &Candidate,
        file: &CatalogArtifact,
        intent: &IntentPolicy,
        reasons: &mut Vec<Reason>,
    ) -> Option<MemoryPlan> {
        let Some(mut weights) = candidate.weights_bytes else {
            reasons.push(Reason::new(
                ReasonCode::SizeUnknown,
                format!(
                    "This release has no pin for `{}`, so its size is not known.",
                    candidate.artifact
                ),
            ));
            return None;
        };
        // A model of several files holds every part beside the main one (D-F06-77).
        for part in &file.parts {
            let Some(bytes) = part.bytes else {
                reasons.push(Reason::new(
                    ReasonCode::SizeUnknown,
                    format!(
                        "This release has no pin for `{}`, the part `{}` of `{}`, so the size of \
                         the model is not known.",
                        part.artifact, part.role, candidate.artifact
                    ),
                ));
                return None;
            };
            weights = weights.saturating_add(bytes);
        }
        let Some(budgets) = &self.budgets else {
            reasons.push(Reason::new(
                ReasonCode::MemoryBudgetUnknown,
                "This release carries no class rules, so there is no memory budget to plan \
                 against.",
            ));
            return None;
        };
        let stated = self.engines.buffers(candidate.engine.as_str());
        // What was observed of this engine on this machine replaces the part of its buffers
        // that is a proposal (D-F06-31).
        let seen = self
            .inputs
            .calibration
            .as_ref()
            .and_then(|calibration| calibration.buffers(&candidate.engine, candidate.backend));
        let observed = match (&stated, seen) {
            (EngineBuffers::Stated(entry), Some(seen)) => Some(with_observed(entry, seen)),
            _ => None,
        };
        let buffers = observed.as_ref().map_or(stated, EngineBuffers::Stated);
        let sequences = self.workload.and_then(|found| found.sequences).unwrap_or(1);
        match self.cost.memory {
            Memory::Grows => {}
            Memory::Fixed | Memory::FixedWithWorkingSet => {
                return self.fixed_memory(
                    model,
                    (candidate, weights),
                    intent,
                    &buffers,
                    budgets,
                    sequences,
                    reasons,
                );
            }
            Memory::Held => {
                return self.held_memory(model, (candidate, weights), &buffers, budgets, reasons);
            }
        }
        // The working context is the larger of the intent's and the workload's, and the plan is
        // made for the workload's sequences (D-F06-47, D-F06-47a).
        let workload_floor = self.workload_floor(intent);
        let floor = workload_floor.or(intent.min_context);
        // A model nobody has run that states no layers is planned from what it states (D-F06-98).
        if fire_types::is_untested_model(&model.id) && model.architecture.is_none() {
            return match crate::untested::plan_weights(
                model, weights, &buffers, budgets, floor, sequences,
            ) {
                Ok(plan) => Some(plan),
                Err(why) => {
                    reasons.extend(why);
                    None
                }
            };
        }
        let rule = ContextRule::text(floor, self.request.reviewed_context);
        match plan_transformer(model, weights, &buffers, budgets, rule, sequences, None) {
            Ok(plan) => Some(plan),
            Err(why) => {
                reasons.extend(why.into_iter().map(|reason| {
                    match (self.workload, workload_floor, model.context) {
                        (Some(workload), Some(floor), Some(context))
                            if reason.code == ReasonCode::NativeContextBelowIntentMinimum =>
                        {
                            Reason::new(
                                ReasonCode::NativeContextBelowWorkloadMinimum,
                                format!(
                                    "The native context of `{}` is {} tokens, and the `{}` \
                                     workload reserves a working context of {floor}.",
                                    model.id, context.native, workload.id
                                ),
                            )
                        }
                        _ => reason,
                    }
                }));
                None
            }
        }
    }

    /// What was observed of this model's working set on this engine, which replaces its
    /// proposal terms (D-F06-72).
    fn observed_working_set(
        &self,
        candidate: &Candidate,
    ) -> Option<&fire_types::calibration::WorkingSetCalibration> {
        self.inputs.calibration.as_ref().and_then(|calibration| {
            calibration.working_set(&candidate.engine, candidate.backend, &candidate.model)
        })
    }

    /// `embeddings`, `rerank`, `realtime`: the planner of text at a fixed context (D-F06-65):
    /// the entry's `serving.max_input_tokens`, else its native context; for `realtime`, the
    /// intent's working context, and the model's working set beside it.
    #[allow(clippy::too_many_arguments)]
    fn fixed_memory(
        &self,
        model: &ModelEntry,
        (candidate, weights): (&Candidate, u64),
        intent: &IntentPolicy,
        buffers: &EngineBuffers<'_>,
        budgets: &Budgets,
        sequences: u32,
        reasons: &mut Vec<Reason>,
    ) -> Option<MemoryPlan> {
        let native = model.context.map(|context| context.native);
        let working = if self.cost.memory == Memory::FixedWithWorkingSet {
            match working_set(model, model.slot, self.observed_working_set(candidate)) {
                Ok(found) => Some(found),
                Err(reason) => {
                    reasons.push(reason);
                    return None;
                }
            }
        } else {
            None
        };
        let tokens = if working.is_some() {
            intent.min_context.or(native)
        } else {
            model
                .serving
                .as_ref()
                .and_then(|serving| serving.max_input_tokens)
                .or(native)
        };
        let Some(tokens) = tokens else {
            reasons.push(Reason::new(
                ReasonCode::PlanningFieldsMissing,
                format!(
                    "The entry of `{}` lacks its `context`, so the context it is served at, and \
                     its memory, cannot be planned.",
                    model.id
                ),
            ));
            return None;
        };
        match plan_transformer(
            model,
            weights,
            buffers,
            budgets,
            ContextRule::Fixed(tokens),
            sequences,
            working.as_ref(),
        ) {
            Ok(plan) => Some(plan),
            Err(why) => {
                reasons.extend(why);
                None
            }
        }
    }

    /// `stt`, `tts`, `image`, `video`: weights, buffers and the working set the entry states
    /// (D-F06-67).
    fn held_memory(
        &self,
        model: &ModelEntry,
        (candidate, weights): (&Candidate, u64),
        buffers: &EngineBuffers<'_>,
        budgets: &Budgets,
        reasons: &mut Vec<Reason>,
    ) -> Option<MemoryPlan> {
        let working = match working_set(model, model.slot, self.observed_working_set(candidate)) {
            Ok(found) => found,
            Err(reason) => {
                reasons.push(reason);
                return None;
            }
        };
        match plan_held(model, weights, buffers, budgets, &working) {
            Ok(plan) => Some(plan),
            Err(why) => {
                reasons.extend(why);
                None
            }
        }
    }

    /// The figure of a slot other than `text` (D-F06-66, D-F06-68), calibrated where this machine
    /// measured it (D-F06-72), and judged against the slot's floor in its own direction
    /// (D-F06-70).
    fn figure(
        &self,
        model: &ModelEntry,
        candidate: &Candidate,
        plan: &MemoryPlan,
        reasons: &mut Vec<Reason>,
        notes: &mut Vec<Reason>,
    ) -> Option<SlotEstimate> {
        let (Some(metric), Some(coefficient)) = (self.cost.metric, self.cost.coefficient) else {
            reasons.push(Reason::new(
                ReasonCode::NoSpeedPrior,
                format!(
                    "The knowledge base has no figure of the `{}` slot to estimate in this \
                     milestone, so `{}` cannot be ranked by one.",
                    model.slot, model.id
                ),
            ));
            return None;
        };
        let view = CandidateView {
            candidate,
            request: self.request,
            moe: model.params.moe,
            placement: Some(plan.placement),
        };
        let facts = self.facts(&view);
        let serving = model.serving.as_ref();
        let at = PlannedAt {
            active_b: model.params.active_b,
            pixels: serving.and_then(|serving| {
                serving.pixels.or_else(|| {
                    serving
                        .width
                        .zip(serving.height)
                        .and_then(|(width, height)| width.checked_mul(height))
                })
            }),
            steps: serving.and_then(|serving| serving.steps),
            frames: serving.and_then(|serving| serving.frames),
        };
        let (mut estimate, about) = match estimate_figure(
            metric,
            coefficient,
            self.cost.beside,
            model.params,
            at,
            candidate.backend,
            &plan.devices,
            &facts,
            &self.inputs.priors,
            &model.id,
        ) {
            Ok(found) => found,
            Err(why) => {
                reasons.extend(why);
                return None;
            }
        };
        notes.extend(about);
        if let Some(calibration) = &self.inputs.calibration {
            calibrate_figure(&mut estimate, calibration, candidate, notes);
        }
        if let Some(floor) = self
            .slot_policy
            .and_then(|policy| policy.speed_floor)
            .filter(|floor| floor.is_finite() && *floor > 0.0)
        {
            judge_slot_floor(&estimate, floor, reasons, notes);
        }
        Some(estimate)
    }

    fn speed(
        &self,
        model: &ModelEntry,
        candidate: &Candidate,
        plan: &MemoryPlan,
        intent: &IntentPolicy,
        reasons: &mut Vec<Reason>,
        notes: &mut Vec<Reason>,
    ) -> Option<SpeedEstimate> {
        let view = CandidateView {
            candidate,
            request: self.request,
            moe: model.params.moe,
            placement: Some(plan.placement),
        };
        let facts = self.facts(&view);
        let (mut estimate, about) = match estimate_speed(
            model.params,
            candidate.backend,
            &plan.devices,
            &facts,
            &self.inputs.priors,
        ) {
            Ok(found) => found,
            Err(why) => {
                reasons.extend(why);
                return None;
            }
        };
        notes.extend(about);
        if let Some(calibration) = &self.inputs.calibration {
            calibrate(&mut estimate, calibration, candidate, notes);
        }

        if let Some(floor) = intent.speed_floor_tps {
            if estimate.tg_tps.mid < floor {
                reasons.push(Reason::new(
                    ReasonCode::BelowSpeedFloor,
                    format!(
                        "Predicted at {:.1} tokens per second ({:.1} to {:.1}), under this \
                         intent's floor of {floor}.",
                        estimate.tg_tps.mid, estimate.tg_tps.low, estimate.tg_tps.high
                    ),
                ));
            } else if estimate.tg_tps.low < floor {
                notes.push(Reason::new(
                    ReasonCode::SpeedFloorWithinRange,
                    format!(
                        "The low end of the prediction, {:.1} tokens per second, is under this \
                         intent's floor of {floor}.",
                        estimate.tg_tps.low
                    ),
                ));
            }
        }
        Some(estimate)
    }
}

/// A slot's floor in its own unit and direction (D-F06-70): where more is better, a middle under
/// it keeps the candidate out and a low end under it is said; where less is better, a middle
/// over it keeps it out and a high end over it is said.
fn judge_slot_floor(
    estimate: &SlotEstimate,
    floor: f64,
    reasons: &mut Vec<Reason>,
    notes: &mut Vec<Reason>,
) {
    let figure = estimate.figure;
    let metric = estimate.metric;
    let what = metric.unit();
    let (beyond, worst_beyond, worst) = if metric.higher_is_better() {
        (figure.mid < floor, figure.low < floor, figure.low)
    } else {
        (figure.mid > floor, figure.high > floor, figure.high)
    };
    if beyond {
        reasons.push(Reason::new(
            ReasonCode::BelowSpeedFloor,
            format!(
                "Predicted at {} {what} ({} to {}), slower than this intent's floor for the \
                 slot of {floor}.",
                figure_text(figure.mid),
                figure_text(figure.low),
                figure_text(figure.high)
            ),
        ));
    } else if worst_beyond {
        notes.push(Reason::new(
            ReasonCode::SpeedFloorWithinRange,
            format!(
                "The slow end of the prediction, {} {what}, is slower than this intent's floor \
                 for the slot of {floor}.",
                figure_text(worst)
            ),
        ));
    }
}

/// A figure for a sentence: three significant digits, which a time of a few hundredths of a
/// second and a rate of thousands both keep.
fn figure_text(value: f64) -> String {
    let rounded: f64 = format!("{value:.2e}").parse().unwrap_or(value);
    format!("{rounded}")
}

/// A slot's figure as this machine measured it (D-F06-72): the calibration's ratio is of a speed
/// in the better direction, so a rate is multiplied by it and a time divided, at each end of the
/// range, at the level `calibrated`.
fn calibrate_figure(
    estimate: &mut SlotEstimate,
    calibration: &Calibration,
    candidate: &Candidate,
    notes: &mut Vec<Reason>,
) {
    let devices: Vec<String> = estimate
        .basis
        .iter()
        .map(|basis| basis.device.clone())
        .collect();
    let Some(entry) = calibration.speed_of(
        estimate.metric,
        &candidate.engine,
        candidate.backend,
        &devices,
    ) else {
        return;
    };
    if !(entry.ratio.is_finite() && entry.ratio > 0.0) {
        return;
    }
    let by = if estimate.metric.higher_is_better() {
        entry.ratio
    } else {
        1.0 / entry.ratio
    };
    let prior = estimate.figure.mid;
    estimate.figure = SpeedRange {
        low: estimate.figure.low * by,
        mid: estimate.figure.mid * by,
        high: estimate.figure.high * by,
    };
    estimate.level = EvidenceLevel::Calibrated;
    notes.push(Reason::new(
        ReasonCode::SpeedCalibrated,
        format!(
            "Calibrated on this machine: `{}` was measured here {:.2} times as fast as its prior \
             gives, over {} recorded benchmark(s), so {} {} becomes {}.",
            candidate.engine,
            entry.ratio,
            entry.observations.len(),
            figure_text(prior),
            estimate.metric.unit(),
            figure_text(estimate.figure.mid)
        ),
    ));
}

/// The estimate as this machine measured it, where it measured this engine on these devices
/// (D-F06-30, D-F06-37): each end of the prior's range taken the calibration's ratio times, at
/// the level `calibrated`, with a note that says from how much.
fn calibrate(
    estimate: &mut SpeedEstimate,
    calibration: &Calibration,
    candidate: &Candidate,
    notes: &mut Vec<Reason>,
) {
    let devices: Vec<String> = estimate
        .basis
        .iter()
        .map(|basis| basis.device.clone())
        .collect();
    let Some(entry) = calibration.speed(&candidate.engine, candidate.backend, &devices) else {
        return;
    };
    let prior = estimate.tg_tps.mid;
    estimate.tg_tps = SpeedRange {
        low: estimate.tg_tps.low * entry.ratio,
        mid: estimate.tg_tps.mid * entry.ratio,
        high: estimate.tg_tps.high * entry.ratio,
    };
    estimate.level = EvidenceLevel::Calibrated;
    notes.push(Reason::new(
        ReasonCode::SpeedCalibrated,
        format!(
            "Calibrated on this machine: `{}` was measured here at {:.2} times what its prior \
             gives, over {} recorded benchmark(s), so {:.1} tokens per second becomes {:.1}.",
            candidate.engine,
            entry.ratio,
            entry.observations.len(),
            prior,
            estimate.tg_tps.mid
        ),
    ));
}

// ── ordering the ones that passed ────────────────────────────────────────────

/// A weight that takes part: stated, finite and above nought.
fn weighing(weight: Option<f64>) -> Option<f64> {
    weight.filter(|weight| weight.is_finite() && *weight > 0.0)
}

/// The row of a model's quality that speaks for the task: the first with a usable score.
fn quality_for<'e>(model: &'e ModelEntry, task: Option<&str>) -> Option<(&'e QualityEntry, f64)> {
    let task = task?;
    model.quality.iter().find_map(|row| {
        let score = row
            .score
            .filter(|score| score.is_finite() && *score > 0.0)?;
        (row.task.as_deref() == Some(task)).then_some((row, score))
    })
}

/// How far the nearest intent an entry suggests is from the requested one, on the policy's own
/// `preference` axis.
fn intent_distance(
    model: &ModelEntry,
    request: &RankRequest,
    policy: &IntentsPolicy,
) -> Option<f64> {
    let here = policy.intent(request.intent)?.preference;
    model
        .intents_hint
        .iter()
        .filter_map(|hint| Some((policy.intent(*hint)?.preference - here).abs()))
        .min_by(f64::total_cmp)
}

/// The place of a file's maker when everything else is equal: the model's publisher first.
const fn trust_place(trust: ArtifactTrust) -> u8 {
    match trust {
        ArtifactTrust::Vendor => 0,
        ArtifactTrust::MaintainerMirror => 1,
        ArtifactTrust::Community => 2,
    }
}

/// Smaller first; a value that is not there goes last.
fn nearer(left: Option<f64>, right: Option<f64>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => left.total_cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// Larger first; a value that is not there goes last.
fn higher(left: Option<f64>, right: Option<f64>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => right.total_cmp(&left),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// The weights of the utility's terms for one intent: quality, speed, fidelity.
///
/// They are the intent's `weights`; where the policy gives none, its `preference` is the split
/// between speed and quality, as the policy defines that scalar, and fidelity has no weight.
fn weights(intent: &IntentPolicy) -> (Option<f64>, Option<f64>, Option<f64>) {
    match intent.weights {
        Some(weights) => (
            weighing(weights.quality),
            weighing(weights.speed),
            weighing(weights.fidelity),
        ),
        None => (
            weighing(Some(intent.preference)),
            weighing(Some(1.0 - intent.preference)),
            None,
        ),
    }
}

/// Each candidate's quality for the task, and whether quality takes part in the scores.
///
/// It takes part only when every candidate that passed has a score for the task, on one metric.
/// Otherwise the ranking would order models by which of them happened to be measured: a term
/// some lack is left out of every score, and the ranking says so once.
fn quality_terms(
    passed: &[Kept<'_>],
    weight: Option<f64>,
    task: Option<&str>,
    problems: &mut Vec<Reason>,
) -> (Vec<Option<f64>>, bool) {
    let rows: Vec<Option<(&QualityEntry, f64)>> = passed
        .iter()
        .map(|kept| quality_for(kept.entry, task))
        .collect();
    let known = rows.iter().flatten().count();
    let metrics: BTreeSet<Option<&str>> = rows
        .iter()
        .flatten()
        .map(|(row, _)| row.metric.as_deref())
        .collect();
    let on_one_metric = metrics.len() <= 1;
    let compared = weight.is_some() && known == passed.len() && on_one_metric;
    if weight.is_some() && !compared {
        let why = match task {
            None => "The intents policy weighs quality, and the request names no task to judge \
                     it for, so quality took part in no candidate's score."
                .to_owned(),
            Some(task) if known == passed.len() => format!(
                "The intents policy weighs quality, and the scores for `{task}` are on different \
                 metrics, so quality took part in no candidate's score."
            ),
            Some(task) => format!(
                "The intents policy weighs quality, and {known} of the {} candidates that passed \
                 have a score for `{task}`, so quality took part in no candidate's score: a \
                 model is not ranked up or down for having been measured.",
                passed.len()
            ),
        };
        // The same sentence says what stands in for the term, so that nobody reads the order
        // as the score's.
        problems.push(Reason::new(
            ReasonCode::TermNotCompared,
            format!(
                "{why} Until it does, what each entry suggests for the intent leads the order \
                 and the score follows."
            ),
        ));
    }
    (
        rows.into_iter()
            .map(|row| row.map(|(_, value)| value))
            .collect(),
        compared,
    )
}

/// What the ranking was asked, as the ordering needs it.
struct Asked<'a> {
    intent: &'a IntentPolicy,
    policy: &'a IntentsPolicy,
    request: &'a RankRequest,
    /// The task quality is judged for (D-F06-44): the caller's, or the workload's under an intent
    /// that asks for it.
    task: Option<&'a str>,
    /// The intent's floor, cap and task for a slot other than `text` (D-F06-70).
    slot: Option<&'a SlotPolicy>,
}

/// A candidate on its way to its place.
struct Placed<'a> {
    kept: Kept<'a>,
    utility: Utility,
    distance: Option<f64>,
    /// What was read of its quality, under an intent that ranks by quality for the task.
    reading: Option<QualityReading>,
}

impl Placed<'_> {
    /// The quality value that took part in the score.
    fn compared_quality(&self) -> Option<f64> {
        self.utility
            .quality
            .filter(|term| term.compared)
            .map(|term| term.value)
    }
}

fn order(
    passed: Vec<Kept<'_>>,
    asked: &Asked<'_>,
    problems: &mut Vec<Reason>,
) -> Vec<RankedCandidate> {
    if passed.is_empty() {
        return Vec::new();
    }
    let (quality_weight, speed_weight, fidelity_weight) = weights(asked.intent);

    if fidelity_weight.is_some() {
        problems.push(Reason::new(
            ReasonCode::TermNotComputed,
            "The intents policy weighs fidelity, and nothing in this release says which number \
             that term reads or how it maps to a score, so it took part in no candidate's score.",
        ));
    }

    // An intent that ranks by quality for the task, with a task and a weight for it, takes the
    // two groups of D-F06-46; any other ranking is ordered as D-F06-24 says.
    let by_task = asked
        .task
        .filter(|_| asked.intent.quality_by_task)
        .zip(quality_weight);
    let weights = (quality_weight, speed_weight, fidelity_weight);
    let mut placed = match by_task {
        // D-F06-46a: with no score for the task among the candidates, there is no quality to rank
        // by, and the ranking says so.
        Some((task, _)) if !any_scored(&passed, asked, task) => {
            problems.push(Reason::new(
                ReasonCode::TermNotCompared,
                format!(
                    "This intent ranks by quality for `{task}`, and none of the {} candidates that \
                     passed has a score for it{}, so quality took part in no candidate's score. \
                     Until one has, what each entry suggests for the intent leads the order and \
                     the score follows.",
                    passed.len(),
                    metric_of(asked, task)
                        .map(|metric| format!(" on `{metric}`"))
                        .unwrap_or_default()
                ),
            ));
            let none = vec![None; passed.len()];
            by_suggestion_until_compared(passed, asked, weights, (none, false))
        }
        Some((task, weight)) => by_quality_for_the_task(
            passed,
            asked,
            task,
            weight,
            speed_weight,
            fidelity_weight.is_none(),
        ),
        None => {
            let qualities = quality_terms(&passed, quality_weight, asked.task, problems);
            by_suggestion_until_compared(passed, asked, weights, qualities)
        }
    };
    defer_offloaded(&mut placed, asked.intent);

    let total = placed.len();
    placed
        .into_iter()
        .zip(1_u32..)
        .map(|(item, rank)| {
            let suggested = item.kept.entry.intents_hint.contains(&asked.request.intent);
            RankedCandidate {
                rank,
                why: why(
                    &item.kept,
                    rank,
                    total,
                    asked.request,
                    suggested,
                    item.distance,
                    item.reading.as_ref(),
                ),
                candidate: item.kept.candidate,
                memory: item.kept.memory,
                speed: item.kept.speed,
                utility: item.utility,
                suggested_for_intent: suggested,
                intent_distance: item.distance,
                quality: item.reading,
                notes: item.kept.notes,
                estimate: item.kept.estimate,
            }
        })
        .collect()
}

/// D-F06-24's last lines: the file's maker, the larger served context, then the ids, so that the
/// order is the same on every run.
fn tiebreak(left: &Kept<'_>, right: &Kept<'_>) -> Ordering {
    trust_place(left.candidate.trust)
        .cmp(&trust_place(right.candidate.trust))
        .then_with(|| right.memory.context.cmp(&left.memory.context))
        .then_with(|| left.candidate.model.cmp(&right.candidate.model))
        .then_with(|| left.candidate.artifact.cmp(&right.candidate.artifact))
        .then_with(|| left.candidate.engine.cmp(&right.candidate.engine))
}

/// D-F06-23 and D-F06-24: quality takes part only when every candidate has it, and until then
/// the suggestion leads.
fn by_suggestion_until_compared<'a>(
    passed: Vec<Kept<'a>>,
    asked: &Asked<'_>,
    (quality_weight, speed_weight, fidelity_weight): (Option<f64>, Option<f64>, Option<f64>),
    (qualities, quality_compared): (Vec<Option<f64>>, bool),
) -> Vec<Placed<'a>> {
    let mut placed: Vec<Placed<'a>> = passed
        .into_iter()
        .zip(qualities)
        .map(|(mut kept, quality)| {
            let quality = quality_weight
                .zip(quality)
                .map(|(weight, value)| UtilityTerm {
                    value,
                    weight,
                    compared: quality_compared,
                });
            let speed = speed_weight.map(|weight| UtilityTerm {
                value: kept.speed_term(asked),
                weight,
                compared: true,
            });
            if quality_weight.is_some() && quality.is_none() {
                kept.notes.push(Reason::new(
                    ReasonCode::QualityUnknown,
                    match asked.task {
                        Some(task) => format!(
                            "This release states no quality score of `{}` for `{task}`. It is \
                             ranked on what is known, and no lower for that.",
                            kept.entry.id
                        ),
                        None => format!(
                            "No task was named, so the quality of `{}` was not judged.",
                            kept.entry.id
                        ),
                    },
                ));
            }
            let utility = Utility {
                score: geometric_mean(&[quality, speed]),
                quality,
                speed,
                fidelity: None,
                complete: fidelity_weight.is_none()
                    && (quality_weight.is_none() || quality_compared),
            };
            let distance = intent_distance(kept.entry, asked.request, asked.policy);
            Placed {
                kept,
                utility,
                distance,
                reading: None,
            }
        })
        .collect();

    // What the entry authors suggest for the intent stands in for the quality the scores lack, and
    // for exactly as long as they lack it: while quality is weighed and not compared, the
    // suggestion leads and the score follows. The moment quality is compared across every
    // candidate that passed, the score leads and the suggestion only parts two equal scores. No
    // release, no flag and no edit here switches it over: the data does (spec F06, D-F06-24).
    let suggestion_leads = quality_weight.is_some() && !quality_compared;

    placed.sort_by(|left, right| {
        let by_suggestion = nearer(left.distance, right.distance);
        let by_score = higher(left.utility.score, right.utility.score);
        let (leading, following) = if suggestion_leads {
            (by_suggestion, by_score)
        } else {
            (by_score, by_suggestion)
        };
        leading
            .then(following)
            .then_with(|| tiebreak(&left.kept, &right.kept))
    });
    placed
}

/// D-F06-46: the candidates with a value for the task first, by the score; those without after
/// them, as a ranking without the term is ordered, each saying why it is there.
fn by_quality_for_the_task<'a>(
    passed: Vec<Kept<'a>>,
    asked: &Asked<'_>,
    task: &str,
    quality_weight: f64,
    speed_weight: Option<f64>,
    fidelity_unweighted: bool,
) -> Vec<Placed<'a>> {
    let policy = asked.policy.quality.as_ref();
    let mut placed: Vec<Placed<'a>> = passed
        .into_iter()
        .map(|mut kept| {
            let reading = read_quality(kept.entry, kept.candidate.quant.as_deref(), task, policy);
            let quality = reading.value.map(|value| UtilityTerm {
                value,
                weight: quality_weight,
                compared: true,
            });
            let speed = speed_weight.map(|weight| UtilityTerm {
                value: kept.speed_term(asked),
                weight,
                compared: true,
            });
            if quality.is_none() {
                kept.notes.push(Reason::new(
                    ReasonCode::QualityUnknownRankedLast,
                    format!(
                        "This release states no quality score of `{}` for `{task}`{}, so it is \
                         ranked after every model that has one.",
                        kept.entry.id,
                        reading
                            .metric
                            .as_ref()
                            .map(|metric| format!(" on `{metric}`"))
                            .unwrap_or_default()
                    ),
                ));
            }
            let utility = Utility {
                score: geometric_mean(&[quality, speed]),
                quality,
                speed,
                fidelity: None,
                complete: fidelity_unweighted && quality.is_some(),
            };
            let distance = intent_distance(kept.entry, asked.request, asked.policy);
            Placed {
                kept,
                utility,
                distance,
                reading: Some(reading),
            }
        })
        .collect();

    placed.sort_by(|left, right| {
        let unscored = |item: &Placed<'_>| item.utility.quality.is_none();
        let by_suggestion = nearer(left.distance, right.distance);
        let by_score = higher(left.utility.score, right.utility.score);
        // Of two equal scores, the better build first: two builds of one model whose
        // retention is not known score alike, and the policy's ladder says which keeps more.
        let by_build = nearer(rung(asked, &left.kept), rung(asked, &right.kept));
        let within = if unscored(left) {
            by_suggestion.then(by_score)
        } else {
            by_score.then(by_build).then(by_suggestion)
        };
        unscored(left)
            .cmp(&unscored(right))
            .then(within)
            .then_with(|| tiebreak(&left.kept, &right.kept))
    });
    placed
}

/// The metric the policy compares a task's scores on, where it names one.
fn metric_of<'p>(asked: &Asked<'p>, task: &str) -> Option<&'p str> {
    asked
        .policy
        .quality
        .as_ref()
        .and_then(|policy| policy.metrics.get(task))
        .map(String::as_str)
}

/// Whether any candidate that passed has a value for the task (D-F06-46a).
fn any_scored(passed: &[Kept<'_>], asked: &Asked<'_>, task: &str) -> bool {
    passed.iter().any(|kept| {
        read_quality(
            kept.entry,
            kept.candidate.quant.as_deref(),
            task,
            asked.policy.quality.as_ref(),
        )
        .value
        .is_some()
    })
}

/// The speed term's value: the predicted speed, at most the intent's cap where it states one
/// (D-F06-45a). Above the cap a candidate is fast enough, and faster counts for nothing more.
fn speed_term(predicted: f64, intent: &IntentPolicy) -> f64 {
    intent
        .speed_cap_tps
        .filter(|cap| cap.is_finite() && *cap > 0.0)
        .map_or(predicted, |cap| predicted.min(cap))
}

/// Where a candidate's label stands on the policy's ladder, best first; absent when it is not
/// on it.
#[allow(clippy::cast_precision_loss)]
fn rung(asked: &Asked<'_>, kept: &Kept<'_>) -> Option<f64> {
    let label = kept.candidate.quant.as_deref()?;
    asked
        .policy
        .quant_ladder
        .iter()
        .position(|rung| rung == label)
        // A place is a count of rungs, far below where a float loses a whole number.
        .map(|place| place as f64)
}

/// What a model's entry says of its quality for the task, taken at its basis and kept by its
/// build (D-F06-45): `value = score × factor × retention`, a factor that is not known taken as
/// one.
fn read_quality(
    entry: &ModelEntry,
    quant: Option<&str>,
    task: &str,
    policy: Option<&QualityPolicy>,
) -> QualityReading {
    let wanted = policy.and_then(|policy| policy.metrics.get(task));
    let row = entry.quality.iter().find(|row| {
        row.task.as_deref() == Some(task)
            && wanted.is_none_or(|metric| row.metric.as_ref() == Some(metric))
            && row
                .score
                .is_some_and(|score| score.is_finite() && score > 0.0)
    });
    let Some(row) = row else {
        return QualityReading {
            task: task.to_owned(),
            metric: wanted.cloned(),
            score: None,
            basis: None,
            factor: None,
            retention: None,
            value: None,
        };
    };
    let factor = row
        .basis
        .and_then(|basis| policy.and_then(|policy| policy.basis_factors.get(&basis).copied()))
        .filter(|factor| factor.is_finite() && *factor > 0.0);
    // The first build row of this label on a metric the policy reads as a retention: its value,
    // or nothing when it states none.
    let retention = quant
        .and_then(|label| {
            entry.quality.iter().find(|build| {
                build.quant.as_deref() == Some(label)
                    && build.metric.as_ref().is_some_and(|metric| {
                        policy.is_some_and(|policy| policy.retention_metrics.contains(metric))
                    })
            })
        })
        .and_then(|build| build.value)
        .filter(|kept| kept.is_finite() && *kept > 0.0);
    QualityReading {
        task: task.to_owned(),
        metric: row.metric.clone(),
        score: row.score,
        basis: row.basis,
        factor,
        retention,
        value: row
            .score
            .map(|score| score * factor.unwrap_or(1.0) * retention.unwrap_or(1.0)),
    }
}

/// D-F06-48: a candidate that keeps weights in system memory beside a card stands before the best
/// one that runs whole on the device only when the intent allows it and, under a margin, its
/// quality leads by that margin. Those that do not move to just after it, in their order.
fn defer_offloaded(placed: &mut Vec<Placed<'_>>, intent: &IntentPolicy) {
    let never = intent.offload_never_first;
    let margin = intent
        .offload_margin
        .filter(|margin| margin.is_finite() && *margin >= 0.0);
    if !never && margin.is_none() {
        return;
    }
    let Some(at) = placed
        .iter()
        .position(|item| item.kept.memory.placement == PlacementKind::Full)
    else {
        return;
    };
    if at == 0 {
        return;
    }
    let mut rest = placed.split_off(at);
    let best = rest.remove(0);
    let best_value = best.compared_quality();
    let best_name = best.kept.candidate.artifact.clone();
    let points = margin.unwrap_or_default();

    let mut stays = Vec::new();
    let mut moved = Vec::new();
    for mut item in placed.drain(..) {
        let value = item.compared_quality();
        let leads = value
            .zip(best_value)
            .is_some_and(|(value, best)| value >= best + points);
        if !never && leads {
            stays.push(item);
            continue;
        }
        let name = &item.kept.candidate.artifact;
        let detail = match (never, value.zip(best_value)) {
            (true, _) => format!(
                "`{name}` keeps part of its weights in system memory beside the card, and this \
                 intent never ranks such a plan before one that runs whole on the device, so it \
                 stands after `{best_name}`."
            ),
            (false, Some((value, best))) => format!(
                "`{name}` keeps part of its weights in system memory beside the card, and its \
                 quality ({value:.1}) does not lead that of `{best_name}` ({best:.1}), which runs \
                 whole on the device, by this intent's margin of {points} points, so it stands \
                 after it."
            ),
            (false, None) => format!(
                "`{name}` keeps part of its weights in system memory beside the card, and its \
                 quality cannot be compared with that of `{best_name}`, which runs whole on the \
                 device, so it does not clear this intent's margin of {points} points and stands \
                 after it."
            ),
        };
        item.kept
            .notes
            .push(Reason::new(ReasonCode::OffloadDeferred, detail));
        moved.push(item);
    }
    placed.extend(stays);
    placed.push(best);
    placed.extend(moved);
    placed.extend(rest);
}

/// The weighted geometric mean of the terms that take part: `exp(Σ w·ln x / Σ w)`.
fn geometric_mean(terms: &[Option<UtilityTerm>]) -> Option<f64> {
    let taking_part = terms
        .iter()
        .flatten()
        .filter(|term| term.compared && term.value.is_finite() && term.value > 0.0);
    let (mut weighted, mut weights) = (0.0_f64, 0.0_f64);
    for term in taking_part {
        weighted += term.weight * term.value.ln();
        weights += term.weight;
    }
    (weights > 0.0).then(|| (weighted / weights).exp())
}

/// Why a candidate stands where it does, in one sentence, from the figures that put it there.
fn why(
    kept: &Kept<'_>,
    rank: u32,
    total: usize,
    request: &RankRequest,
    suggested: bool,
    distance: Option<f64>,
    reading: Option<&QualityReading>,
) -> String {
    let plan = &kept.memory;
    let placed = match (plan.placement, plan.devices.first()) {
        (PlacementKind::Full, Some(device)) => {
            format!("fits whole in {}", place(&device.device))
        }
        (PlacementKind::PartialOffload, Some(device)) => format!(
            "fits with {} of {} layers on {} and the rest in main memory",
            plan.layers_on_best_device.unwrap_or_default(),
            plan.layers.unwrap_or_default(),
            place(&device.device)
        ),
        (_, None) => "fits".to_owned(),
    };
    let served = plan
        .context
        .map(|context| format!(" at a context of {context} tokens"))
        .unwrap_or_default();
    let spare = plan
        .devices
        .iter()
        .map(|device| device.spare_bytes)
        .fold(0, u64::saturating_add);
    let suggestion = if suggested {
        format!("its entry suggests it for `{}`", request.intent.as_str())
    } else if distance.is_some() {
        "its entry suggests it for other intents".to_owned()
    } else {
        "its entry suggests it for no intent".to_owned()
    };
    // What the speed rests on is part of why: a prior with no measured rows behind it is said
    // here, in the sentence the user reads, and not only in a note beside it.
    let rows = match (&kept.speed, &kept.estimate) {
        (Some(speed), _) => speed.basis.iter().map(|basis| basis.prior_rows).min(),
        (None, Some(estimate)) => estimate.basis.iter().map(|basis| basis.prior_rows).min(),
        (None, None) => None,
    }
    .unwrap_or_default();
    let resting = if rows == 0 {
        "a prior that is a proposal with no measured rows behind it".to_owned()
    } else {
        format!("priors pooled from at least {rows} measured rows")
    };
    let quality = reading.map(quality_clause).unwrap_or_default();
    let level = |level: EvidenceLevel| match level {
        EvidenceLevel::Prior => "prior",
        EvidenceLevel::Calibrated => "calibrated",
        EvidenceLevel::Measured => "measured",
    };
    let predicted = match (&kept.speed, &kept.estimate) {
        (Some(speed), _) => format!(
            "{:.1} to {:.1} tokens per second at the `{}` level",
            speed.tg_tps.low,
            speed.tg_tps.high,
            level(speed.level)
        ),
        (None, Some(estimate)) => format!(
            "{} to {} {} at the `{}` level",
            figure_text(estimate.figure.low),
            figure_text(estimate.figure.high),
            estimate.metric.unit(),
            level(estimate.level)
        ),
        (None, None) => "nothing".to_owned(),
    };
    format!(
        "Ranked {rank} of {total} for `{}`: {placed}{served} with {} to spare; predicted \
         {predicted}, resting on {resting}{quality}; {suggestion}.",
        request.intent.as_str(),
        gib(spare),
    )
}

/// What `why` says of a candidate's quality for the task (D-F06-45, D-F06-46).
fn quality_clause(reading: &QualityReading) -> String {
    let task = &reading.task;
    let (Some(value), Some(score)) = (reading.value, reading.score) else {
        return format!(
            "; it has no quality score for `{task}`, so it ranks after every model that has one"
        );
    };
    let metric = reading
        .metric
        .as_ref()
        .map(|metric| format!(" on `{metric}`"))
        .unwrap_or_default();
    let basis = reading.basis.map_or_else(
        || ", a score whose basis the release does not state".to_owned(),
        |basis| format!(", a `{}` score", basis.as_str()),
    );
    let factor = reading
        .factor
        .map(|factor| format!(" taken at {factor}"))
        .unwrap_or_default();
    let retention = reading.retention.map_or_else(
        || ", its build's retention not known".to_owned(),
        |retention| format!(", its build keeping {retention} of it"),
    );
    format!("; quality for `{task}` {value:.1} ({score}{metric}{basis}{factor}{retention})")
}
