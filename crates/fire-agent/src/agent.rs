// SPDX-License-Identifier: Apache-2.0
//! The run: the stages in order, from the start to a plan a person can review
//! (spec F09, D-F09-2 … D-F09-7, D-F09-17, D-F09-18 and D-F09-23).
//!
//! A [`Run`] is the files of one run and where it stands. [`Run::advance`] takes it as far as it
//! goes without a person — to `REVIEW`, to a question nobody has answered, or to a brain that
//! cannot be reached — and it is the same function whether the run is new or was just read back
//! from its files. That is the whole of resuming: nothing here remembers anything the journal
//! does not hold.
//!
//! In this milestone a run ends in `REVIEW`. [`Run::pick`] is the one thing that can follow: the
//! user picks another model, and the pick is checked like any other choice.

use std::collections::BTreeMap;
use std::time::Duration;

use fire_brain::{ActionSchema, Brain, Enumerations};
use fire_types::kb::Slot;
use fire_types::{Intent, JournalRecord, KbRef, PlanId, RankRequest, Residency, RunId, RunState};
use serde_json::Value;

use crate::board::{Board, candidate_id};
use crate::error::AgentError;
use crate::event::{Event, Purpose, Rung};
use crate::files::{Log, RunFiles};
use crate::ladder::{Answer, Asking, Ladder, PICK_WHY, SlotStep, ask, refuse_choice, retry_after};
use crate::limits::Limits;
use crate::plan::{BrainUse, KeptOut, PlanIds, Planning, Ranked, RefusedPick, Review, ReviewHead};
use crate::ports::{Attendance, Knowledge, Planner, User};
use crate::progress::{Progress, SlotOutcome};
use crate::question::Card;
use crate::residency::{ranking_order, reserved_for, residency_of};
use crate::stage::Stage;
use crate::validate::{Checker, Constraints};
use crate::violation::ViolationCode;

/// The slot of the check call. Fire's own identifiers, invented for this one purpose: a check
/// that needed an article present would not be a check of the brain (F07, Q-F07-17).
/// The slot the `BRAIN_CHECK` call offers: an identifier Fire invented for that one call, which
/// no planning call ever offers (spec F07, Q-F07-17).
pub const CHECK_SLOT: &str = "check";
const CHECK_CANDIDATES: [&str; 2] = ["check.first", "check.second"];
const CHECK_REASON: &str = "check.none-fits";
const CHECK_PROMPT: &str = "check";
/// The one sentence of the check call. Fire's own interface text.
const CHECK_GOAL: &str =
    "A check: answer with one action from the list, choosing the first candidate.";

/// The machine a run plans for, as the run needs to know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    /// The profile's hash.
    pub profile_hash: String,
    /// The hardware class the release's rules derive for it.
    pub hardware_class: Option<String>,
    /// The summary every brain call carries: class, tags, usable memory. No identity.
    pub summary: String,
}

/// What a run is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// The machine to plan for.
    pub machine: Machine,
    /// The intent.
    pub intent: Intent,
    /// The slots to plan, in order.
    pub slots: Vec<Slot>,
    /// What the user ruled out.
    pub constraints: Constraints,
    /// Whether the run waits for a person.
    pub attendance: Attendance,
    /// How much the run may ask.
    pub limits: Limits,
    /// How many thinking tokens the brain's catalogue entry allows a planning call.
    pub thinking_budget: u32,
}

/// The run's four ports, besides its files.
pub struct World<'a> {
    /// The brain the run is started with.
    pub brain: &'a dyn Brain,
    /// The verified release, read-only.
    pub knowledge: &'a dyn Knowledge,
    /// The catalog and the estimator.
    pub planner: &'a dyn Planner,
    /// Who answers a question card.
    pub user: &'a mut dyn User,
}

/// The files of `model` the ranking of `slot` kept out, as a review shows them: with what a
/// document shows of one nobody has run (spec F09, D-F09-142).
fn kept_out_of(
    board: &Board,
    knowledge: &dyn Knowledge,
    slot: &str,
    model: &KbRef,
) -> Vec<KeptOut> {
    board
        .kept_out_of_model(slot, model)
        .into_iter()
        .map(|filtered| KeptOut {
            id: candidate_id(&filtered.candidate),
            filtered: filtered.clone(),
            untested: knowledge.untested(&filtered.candidate.artifact),
        })
        .collect()
}

/// How far a run got.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// The plan is written and waits for review. In this milestone a run goes no further.
    Review(Box<Review>),
    /// A question waits for its answer.
    Waiting(Card),
    /// The brain cannot be reached, and the run waits for it.
    Paused {
        /// The brain error's code.
        cause: String,
        /// How long the far side asked to wait, when it said.
        retry_after: Option<Duration>,
    },
    /// The run had already ended.
    Ended(Stage),
}

/// One run: its files, and where it stands.
pub struct Run<'a> {
    files: RunFiles<'a>,
    progress: Progress,
    /// The rankings, asked for once per run and never written: they are a function of the
    /// release, the profile and the intent, all of which the journal records.
    board: Option<Board>,
    /// The review as it was last written into the run's folder (D-F09-37).
    review_document: Option<serde_json::Value>,
}

/// The intents in the order the vocabulary gives them: from speed at one end to capability at
/// the other. Two intents are near when they are close in this order.
const INTENTS: [Intent; 5] = [
    Intent::Fastest,
    Intent::Faster,
    Intent::Balanced,
    Intent::Smarter,
    Intent::Smartest,
];

fn slot_of(name: &str) -> Result<Slot, AgentError> {
    serde_json::from_value(Value::String(name.to_owned())).map_err(|_| AgentError::UnknownSlot {
        slot: name.to_owned(),
    })
}

/// Each slot's choice, for the slots that have one.
fn choices(progress: &Progress) -> BTreeMap<String, String> {
    progress
        .slots
        .iter()
        .filter_map(|(slot, held)| Some((slot.clone(), held.chosen()?.to_owned())))
        .collect()
}

impl<'a> Run<'a> {
    /// A run that has just been created.
    pub fn begin(files: RunFiles<'a>) -> Self {
        Self {
            files,
            progress: Progress::new(),
            board: None,
            review_document: None,
        }
    }

    /// A run read back from its files (D-F09-23).
    ///
    /// The journal says where the run stands. When `run.json` is one move behind it — the
    /// process died between the two writes — the journal wins and the record is rewritten.
    pub fn reopen(mut files: RunFiles<'a>, records: &[JournalRecord]) -> Result<Self, AgentError> {
        // A state this build has no stage for is refused before anything is read into it.
        let recorded = files.stage()?;
        let progress = Progress::fold(records)?;
        if recorded != progress.stage {
            files.settle(progress.stage)?;
        }
        let mut run = Self {
            files,
            progress,
            board: None,
            review_document: None,
        };
        run.record(&Event::Resumed)?;
        Ok(run)
    }

    /// The run's id.
    pub const fn run_id(&self) -> RunId {
        self.files.run_id()
    }

    /// Where the run stands.
    pub const fn progress(&self) -> &Progress {
        &self.progress
    }

    /// The stage the run stands in.
    pub const fn stage(&self) -> Stage {
        self.progress.stage
    }

    fn record(&mut self, event: &Event) -> Result<(), AgentError> {
        self.files.event(self.progress.stage, event)?;
        self.progress.apply_event(event);
        Ok(())
    }

    fn go(&mut self, to: Stage) -> Result<(), AgentError> {
        let from = self.progress.stage;
        self.files.transition(to)?;
        self.progress.moved(from, to);
        Ok(())
    }

    /// The intent the run serves: the one it recorded, or the request's before it has.
    fn intent(&self, request: &Request) -> Intent {
        self.progress.intent.unwrap_or(request.intent)
    }

    /// The slots the run plans, in order: the ones it recorded, or the request's before it has.
    fn slot_order(&self, request: &Request) -> Vec<String> {
        if self.progress.slot_order.is_empty() {
            request
                .slots
                .iter()
                .map(|slot| slot.as_str().to_owned())
                .collect()
        } else {
            self.progress.slot_order.clone()
        }
    }

    /// What the user ruled out: what the run recorded, or the request's before it has.
    fn constraints(&self, request: &Request) -> Constraints {
        if self.progress.intent.is_some() {
            Constraints::from_object(&self.files.run().constraints)
        } else {
            request.constraints.clone()
        }
    }

    /// The plan's residency (D-F09-95): the release's rule that holds, restricted to the run's
    /// slots, and whether the fallback applied because none did. A function of the release,
    /// the machine and the slots, all of which the journal records.
    fn residency(&self, world: &World<'_>, request: &Request) -> (Residency, bool) {
        residency_of(
            world.knowledge.residency_rule().as_ref(),
            &self.slot_order(request),
        )
    }

    /// The rankings of the run's slots, asked for once — and asked again after a choice, for a
    /// plan of several slots (D-F09-96).
    ///
    /// Each slot is ranked in the order of D-F09-96 and told what the slots decided before it
    /// hold (`RankRequest.reserved`), from the choices the journal records: so the board is a
    /// function of the journal, and a run that is read back ranks as it did.
    fn rank(&mut self, world: &World<'_>, request: &Request) -> Result<(), AgentError> {
        if self.board.is_some() {
            return Ok(());
        }
        let intent = self.intent(request);
        let (residency, _) = self.residency(world, request);
        let order = ranking_order(&residency, &self.slot_order(request));
        let decided = choices(&self.progress);
        let mut claims = BTreeMap::new();
        let mut rankings = Vec::new();
        for name in &order {
            let mut ask = self.rank_request(world, request, slot_of(name)?, intent);
            ask.reserved = reserved_for(name, &residency, &order, &claims);
            let ranking = world.planner.rank(&ask);
            let claim = decided.get(name).and_then(|chosen| {
                ranking
                    .ranked
                    .iter()
                    .find(|ranked| candidate_id(&ranked.candidate) == *chosen)
                    .and_then(|ranked| ranked.memory.claim())
            });
            if let Some(claim) = claim {
                claims.insert(name.clone(), claim);
            }
            rankings.push(ranking);
        }
        self.board = Some(Board::new(rankings));
        Ok(())
    }

    /// What the estimator is asked for one slot at one intent.
    fn rank_request(
        &self,
        world: &World<'_>,
        request: &Request,
        slot: Slot,
        intent: Intent,
    ) -> RankRequest {
        // Composed where everything else that ranks composes it (D-F09-36).
        crate::ranking::rank_request(world.knowledge, intent, slot, &self.constraints(request))
    }

    /// For a slot the ranking offered nothing for: the nearest intent for which it offers
    /// something (D-F09-33). Named for the user to choose; never planned for in their place.
    fn nearest_intent(
        &self,
        world: &World<'_>,
        request: &Request,
        slot: &str,
    ) -> Result<Option<Intent>, AgentError> {
        let asked = self.intent(request);
        let kind = slot_of(slot)?;
        let at = |intent: Intent| INTENTS.iter().position(|held| *held == intent).unwrap_or(0);
        let mut others: Vec<Intent> = INTENTS
            .into_iter()
            .filter(|intent| *intent != asked)
            .collect();
        // The nearest first; of two equally near, the one towards speed, where more fits.
        others.sort_by_key(|intent| (at(*intent).abs_diff(at(asked)), at(*intent)));
        Ok(others.into_iter().find(|intent| {
            !world
                .planner
                .rank(&self.rank_request(world, request, kind, *intent))
                .ranked
                .is_empty()
        }))
    }

    /// A run whose machine or release is no longer the one it planned for forgets its choices
    /// and reads both again (D-F09-23).
    fn notice_changed_inputs(
        &mut self,
        world: &World<'_>,
        request: &Request,
    ) -> Result<(), AgentError> {
        let (Some(hash), Some(release)) = (&self.progress.profile_hash, self.progress.kb_release)
        else {
            return Ok(());
        };
        let now = world.knowledge.release();
        if *hash == request.machine.profile_hash && release == now {
            return Ok(());
        }
        if !self.progress.stage.may_move_to(Stage::Probe) {
            return Ok(());
        }
        self.record(&Event::InputsChanged {
            profile_hash: request.machine.profile_hash.clone(),
            kb_release: now,
        })?;
        self.board = None;
        self.go(Stage::Probe)
    }

    /// Takes the run as far as it goes without a person.
    pub fn advance(
        &mut self,
        world: &mut World<'_>,
        request: &Request,
    ) -> Result<Outcome, AgentError> {
        if self.slot_order(request).is_empty() {
            return Err(AgentError::NoSlots);
        }
        self.notice_changed_inputs(world, request)?;
        loop {
            match self.progress.stage {
                Stage::Welcome => self.go(Stage::KbSync)?,
                Stage::KbSync => {
                    self.record(&Event::ReleaseRecorded {
                        kb_release: world.knowledge.release(),
                    })?;
                    self.go(Stage::BrainSelect)?;
                }
                Stage::BrainSelect => {
                    let info = world.brain.info();
                    let event = Event::BrainRecorded {
                        kind: info.kind,
                        brain_id: info.brain_id,
                        provider: info.provider,
                        model: info.model,
                    };
                    let recorded = event.to_outputs();
                    self.record(&event)?;
                    self.files.update(|run| run.brain = Some(recorded))?;
                    self.go(Stage::BrainCheck)?;
                }
                Stage::BrainCheck => {
                    if let Some(paused) = self.check_brain(world, request)? {
                        return Ok(paused);
                    }
                    self.go(Stage::Probe)?;
                }
                Stage::Probe => {
                    self.record(&Event::ProfileRecorded {
                        profile_hash: request.machine.profile_hash.clone(),
                        hardware_class: request.machine.hardware_class.clone(),
                    })?;
                    self.go(Stage::Filter)?;
                }
                Stage::Filter => {
                    self.rank(world, request)?;
                    let slots = self.board.as_ref().map(Board::counts).unwrap_or_default();
                    self.record(&Event::CandidatesRanked { slots })?;
                    self.go(Stage::Intent)?;
                }
                Stage::Intent => {
                    let intent = self.intent(request);
                    let slots = self.slot_order(request);
                    let constraints = self.constraints(request);
                    self.files.update(|run| {
                        run.intent = Some(intent);
                        run.slots.clone_from(&slots);
                        run.constraints = constraints.to_object();
                    })?;
                    self.record(&Event::IntentRecorded { intent, slots })?;
                    self.go(Stage::Plan)?;
                }
                Stage::Plan => {
                    if let Some(stopped) = self.plan_slots(world, request)? {
                        return Ok(stopped);
                    }
                    self.go(Stage::Validate)?;
                }
                Stage::Validate => self.validate(world, request)?,
                Stage::Review => {
                    return self
                        .review(world, request, None)
                        .map(|review| Outcome::Review(Box::new(review)));
                }
                Stage::PausedBrain => {
                    // Being advanced again is being resumed: the run goes back to the stage that
                    // was waiting, which asks the brain again.
                    let back = self.progress.paused_from.unwrap_or(Stage::Plan);
                    self.go(back)?;
                }
                Stage::Failed | Stage::Cancelled => {
                    return Ok(Outcome::Ended(self.progress.stage));
                }
            }
        }
    }

    /// `BRAIN_CHECK`: one constrained call that must validate (D-F09-14).
    fn check_brain(
        &mut self,
        world: &World<'_>,
        request: &Request,
    ) -> Result<Option<Outcome>, AgentError> {
        if self.progress.brain_checked || self.progress.brain_replaced.is_some() {
            return Ok(None);
        }
        let mut schema = ActionSchema::build(
            RunState::Plan,
            Enumerations::new()
                .with_slot(CHECK_SLOT, CHECK_CANDIDATES)
                .with_reasons([CHECK_REASON]),
        );
        // Nobody answers a question in an unattended run (spec F07, D-F07-27).
        if request.attendance == Attendance::Unattended {
            schema = schema.without(fire_brain::ActionName::AskUser);
        }
        // Asked as the real calls are (spec F07, D-F07-26): the release's `PLAN` template as the
        // system prompt when there is one, the goal sentence, and the candidates.
        let template = world.knowledge.prompt(RunState::Plan).ok();
        let context = crate::context::check_context(
            template.as_ref(),
            self.intent(request),
            CHECK_SLOT,
            (CHECK_PROMPT, CHECK_GOAL),
            &CHECK_CANDIDATES,
        );
        let prompt = template
            .as_ref()
            .map_or(CHECK_PROMPT, |template| template.id.as_str());
        let tokens = context.tokens();
        let answer = ask(
            world.brain,
            &mut self.files,
            &mut self.progress,
            &Asking {
                purpose: Purpose::Check,
                slot: None,
                rung: None,
                sample: 1,
                prompt,
                schema: &schema,
                context: &context,
                tokens,
                thinking_budget: 0,
            },
        )?;
        let (cause, delay) = match answer {
            Answer::Action(_) => {
                self.record(&Event::BrainChecked)?;
                return Ok(None);
            }
            Answer::Refused(_) => ("brain_invalid_output".to_owned(), None),
            Answer::Outage(error) => (error.code().to_owned(), retry_after(&error)),
        };
        // A brain that cannot answer the check is not asked to plan.
        match request.attendance {
            Attendance::Attended => {
                self.record(&Event::BrainPaused {
                    cause: cause.clone(),
                    retry_after_s: delay.map(|delay| delay.as_secs()),
                })?;
                self.go(Stage::PausedBrain)?;
                Ok(Some(Outcome::Paused {
                    cause,
                    retry_after: delay,
                }))
            }
            Attendance::Unattended => {
                self.record(&Event::BrainReplaced { cause })?;
                Ok(None)
            }
        }
    }

    /// `PLAN`: one decision per slot, in the order of D-F09-96.
    fn plan_slots(
        &mut self,
        world: &mut World<'_>,
        request: &Request,
    ) -> Result<Option<Outcome>, AgentError> {
        self.rank(world, request)?;
        let intent = self.intent(request);
        let (residency, _) = self.residency(world, request);
        let slots = ranking_order(&residency, &self.slot_order(request));
        let constraints = self.constraints(request);
        let several = slots.len() > 1;
        for slot in &slots {
            // A choice changes what the slots after it are given, so each slot's ranking is
            // asked after the slots before it are decided (D-F09-96). One slot: nothing moves.
            if several {
                self.board = None;
                self.rank(world, request)?;
            }
            let Self {
                files,
                progress,
                board,
                ..
            } = &mut *self;
            let Some(board) = board.as_ref() else {
                return Ok(None);
            };
            let checker = Checker {
                board,
                knowledge: world.knowledge,
                planner: world.planner,
                constraints: &constraints,
                slot_order: &slots,
                residency: &residency,
            };
            // The other slots' choices do not move while this one is settled.
            let beside = choices(progress);
            // A model nobody has run is chosen by a person only (D-F09-142): the knowledge base's
            // default and a person's pick card pass it over unless it is the model named.
            let check = |candidate: &str| {
                crate::validate::untested_wall(board, &constraints, slot, candidate)
                    .or_else(|| checker.check(&beside, slot, candidate))
            };
            let step = Ladder {
                brain: world.brain,
                knowledge: world.knowledge,
                user: &mut *world.user,
                log: &mut *files,
                progress: &mut *progress,
                limits: request.limits,
                attendance: request.attendance,
                machine: &request.machine.summary,
                intent,
                thinking_budget: request.thinking_budget,
            }
            .settle(&board.offer(slot), &check)?;
            match step {
                SlotStep::Settled => {}
                SlotStep::Waiting(card) => return Ok(Some(Outcome::Waiting(card))),
                SlotStep::Paused { cause, retry_after } => {
                    let from = progress.stage;
                    files.transition(Stage::PausedBrain)?;
                    progress.moved(from, Stage::PausedBrain);
                    return Ok(Some(Outcome::Paused { cause, retry_after }));
                }
            }
        }
        Ok(None)
    }

    /// `VALIDATE`: the hard constraints over the whole plan. A refused choice goes back to
    /// `PLAN`, one rung further down its ladder.
    fn validate(&mut self, world: &World<'_>, request: &Request) -> Result<(), AgentError> {
        self.rank(world, request)?;
        let (residency, _) = self.residency(world, request);
        let slots = ranking_order(&residency, &self.slot_order(request));
        let constraints = self.constraints(request);
        let violations = match self.board.as_ref() {
            Some(board) => {
                let mut found = Checker {
                    board,
                    knowledge: world.knowledge,
                    planner: world.planner,
                    constraints: &constraints,
                    slot_order: &slots,
                    residency: &residency,
                }
                .check_all(&choices(&self.progress));
                // A brain's answer is checked here, as every answer is: one that names a model
                // nobody has run, and not the one the person named, is refused (D-F09-142).
                for (slot, held) in &self.progress.slots {
                    if let Some(SlotOutcome::Chosen { candidate, by, .. }) = &held.outcome
                        && *by != fire_types::ChosenBy::User
                        && !found.iter().any(|violation| &violation.slot == slot)
                        && let Some(violation) =
                            crate::validate::untested_wall(board, &constraints, slot, candidate)
                    {
                        found.push(violation);
                    }
                }
                found
            }
            None => Vec::new(),
        };
        if violations.is_empty() {
            self.record(&Event::PlanChecked)?;
            return self.go(Stage::Review);
        }
        for violation in &violations {
            refuse_choice(&mut self.files, &mut self.progress, violation)?;
        }
        self.go(Stage::Plan)
    }

    /// `REVIEW`: the plan is written, unapproved, and the run stops (D-F09-17).
    fn review(
        &mut self,
        world: &World<'_>,
        request: &Request,
        refused_pick: Option<RefusedPick>,
    ) -> Result<Review, AgentError> {
        self.rank(world, request)?;
        let (residency, fallback) = self.residency(world, request);
        let slots = ranking_order(&residency, &self.slot_order(request));
        let info = world.brain.info();
        // A plan that is already on disk is read back, so opening a finished run again gives
        // the same plan and the same id.
        let on_disk = if self.progress.plan_written {
            self.files.plan()?
        } else {
            None
        };
        let Some(board) = self.board.as_ref() else {
            return Err(AgentError::Ranking {
                reason: "the candidates were not ranked".to_owned(),
            });
        };
        let mut nearest = BTreeMap::new();
        for slot in &slots {
            if board
                .ranking(slot)
                .is_some_and(|ranking| ranking.ranked.is_empty())
                && let Some(intent) = self.nearest_intent(world, request, slot)?
            {
                nearest.insert(slot.clone(), intent);
            }
        }
        let planning = Planning {
            board,
            progress: &self.progress,
            knowledge: world.knowledge,
            planner: world.planner,
            slot_order: &slots,
            nearest: &nearest,
            residency: &residency,
            residency_fallback: fallback,
        };
        let (plan, fresh) = match on_disk {
            Some(plan) => (plan, false),
            None => (
                planning.plan(PlanIds {
                    plan_id: PlanId::generate(),
                    run_id: self.files.run_id(),
                    machine_id: self.files.run().machine_id,
                    kb_release: world.knowledge.release(),
                    profile_hash: request.machine.profile_hash.clone(),
                    intent: self.intent(request),
                }),
                true,
            ),
        };
        let review = planning.review(
            plan,
            ReviewHead {
                stage: self.progress.stage,
                hardware_class: request.machine.hardware_class.clone(),
                brain: BrainUse {
                    kind: info.kind,
                    model: info.model,
                    replaced: self.progress.brain_replaced.clone(),
                    calls: self.progress.calls,
                    leaves_machine: info.data_leaves_machine
                        && self.progress.brain_replaced.is_none(),
                },
                refused_pick,
            },
        );
        if fresh {
            let kept = self.files.write_plan(&review.plan)?;
            self.record(&Event::PlanWritten {
                plan_id: review.plan.plan_id,
                kept,
            })?;
        }
        // The review is one of the run's files (D-F09-37). It is derived, so it is written
        // whenever it is made — a run opened again writes the same document again — and the
        // journal says so once per plan, after the file is there for whoever is told.
        self.review_document = Some(self.files.write_review(&review)?);
        if !self.progress.review_written {
            self.record(&Event::ReviewWritten {
                plan_revision: self.files.run().plan_revision,
                complete: review.is_complete(),
            })?;
        }
        Ok(review)
    }

    /// An edit: the user picks a model for a slot (D-F09-18).
    ///
    /// The pick is the best-ranked file of that model for this machine. It is checked like any
    /// other choice. A pick that passes replaces the plan, and F01 keeps the earlier one; a pick
    /// that fails leaves the plan as it was, and the review carries the pick with the
    /// estimator's record of it and the reason.
    pub fn pick(
        &mut self,
        world: &mut World<'_>,
        request: &Request,
        slot: Slot,
        model: &KbRef,
    ) -> Result<Outcome, AgentError> {
        if self.progress.stage != Stage::Review {
            return Err(AgentError::WrongStage {
                found: self.progress.stage,
                needed: Stage::Review,
            });
        }
        self.rank(world, request)?;
        let name = slot.as_str().to_owned();
        let (residency, _) = self.residency(world, request);
        let slots = ranking_order(&residency, &self.slot_order(request));
        if !slots.contains(&name) {
            return Err(AgentError::UnknownSlot { slot: name });
        }
        let constraints = self.constraints(request);
        let Some(board) = self.board.as_ref() else {
            return Err(AgentError::Ranking {
                reason: "the candidates were not ranked".to_owned(),
            });
        };
        let ranked = board.best_of_model(&name, model).cloned();
        let kept_out = kept_out_of(board, world.knowledge, &name, model);
        if ranked.is_none() && kept_out.is_empty() {
            return Err(AgentError::UnknownCandidate {
                slot: name,
                candidate: model.as_str().to_owned(),
            });
        }
        // What the hard constraints say about the pick, beside the other slots' choices.
        let verdict = match &ranked {
            Some(ranked) => Checker {
                board,
                knowledge: world.knowledge,
                planner: world.planner,
                constraints: &constraints,
                slot_order: &slots,
                residency: &residency,
            }
            .check(
                &choices(&self.progress),
                &name,
                &candidate_id(&ranked.candidate),
            )
            .map(|violation| (violation.code, violation.detail)),
            None => Some((
                ViolationCode::Rejected,
                kept_out
                    .iter()
                    .flat_map(|out| out.filtered.reasons.iter())
                    .map(|reason| reason.detail.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            )),
        };

        self.go(Stage::Validate)?;
        self.record(&Event::Picked {
            slot: name.clone(),
            candidate: model.as_str().to_owned(),
        })?;
        let refused = match (verdict, &ranked) {
            (None, Some(ranked)) => {
                self.record(&Event::SlotDecided {
                    slot: name.clone(),
                    candidate: candidate_id(&ranked.candidate),
                    by: fire_types::ChosenBy::User,
                    rung: Rung::User,
                    why: PICK_WHY.to_owned(),
                })?;
                self.record(&Event::PlanChecked)?;
                None
            }
            (verdict, _) => {
                let (code, detail) = verdict.unwrap_or((ViolationCode::Rejected, String::new()));
                self.record(&Event::PickRefused {
                    slot: name.clone(),
                    candidate: model.as_str().to_owned(),
                    violation: code.as_str().to_owned(),
                })?;
                Some(RefusedPick {
                    slot: name,
                    model: model.clone(),
                    violation: code.as_str().to_owned(),
                    detail,
                    kept_out,
                    ranked: ranked.map(|ranked| Ranked {
                        id: candidate_id(&ranked.candidate),
                        untested: world.knowledge.untested(&ranked.candidate.artifact),
                        ranked,
                    }),
                })
            }
        };
        self.go(Stage::Review)?;
        self.review(world, request, refused)
            .map(|review| Outcome::Review(Box::new(review)))
    }

    /// The question card the run waits on, with the slot it was asked for: what an attended
    /// run stopped at (D-F09-21). `None`: it waits on no question.
    pub fn waiting_on(&self) -> Option<(&str, &Card)> {
        self.progress
            .pending
            .as_ref()
            .filter(|_| self.progress.stage == Stage::Plan)
            .map(|(slot, card)| (slot.as_str(), card))
    }

    /// Answers the question card an attended run waits on (D-F09-113; F12's `AR-F09-24`).
    ///
    /// The checks of D-F09-20, each a refusal that writes nothing: the run waits on a card
    /// (`nothing_asked`); `question` names that card as its journal line does — the prepared
    /// question's id, or `free`, or `pick` (`other_question`); `option` is one the card offers,
    /// compared byte for byte (`not_an_option`). An answer that passes is written into the
    /// journal and nothing else is done: the run is carried on by [`Run::advance`], which puts
    /// the answer into the slot's next call as data, or takes the pick, exactly as an answer
    /// given while the run waited would have been (D-F09-21). So the answer is quick, and what
    /// follows it — a brain call — is the caller's to carry, as long as it takes.
    pub fn answer(&mut self, question: &str, option: &str) -> Result<(), AgentError> {
        let Some((slot, card)) = self
            .waiting_on()
            .map(|(slot, card)| (slot.to_owned(), card.clone()))
        else {
            return Err(AgentError::NothingAsked);
        };
        if card.name() != question {
            return Err(AgentError::OtherQuestion {
                asked: card.name().to_owned(),
            });
        }
        card.check(option)?;
        self.record(&Event::QuestionAnswered {
            slot,
            option: option.to_owned(),
        })
    }

    /// The review exactly as it is in the run's folder, once the run has reached `REVIEW`
    /// (D-F09-37). This is the document to print: the same one a reader of the folder gets.
    pub const fn review_document(&self) -> Option<&serde_json::Value> {
        self.review_document.as_ref()
    }

    /// Whether the slot was left without a choice.
    pub fn is_undecided(&self, slot: &str) -> bool {
        matches!(
            self.progress.slot(slot).outcome,
            Some(SlotOutcome::Undecided { .. })
        )
    }
}

#[cfg(test)]
#[path = "agent_tests.rs"]
mod tests;
