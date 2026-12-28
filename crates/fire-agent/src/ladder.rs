// SPDX-License-Identifier: Apache-2.0
//! The fallback ladder for one slot (spec F09, D-F09-10 … D-F09-15).
//!
//! Ask the brain; ask once more with the validator's message; take the knowledge base's default;
//! hand the choice to the user. A brain can move a slot down this ladder and can never move it
//! anywhere else: the only thing that comes back out of a call is one action, validated here a
//! second time against the identifiers this call offered, and a refused answer changes nothing
//! but the rung.
//!
//! The ladder works on identifiers alone. What a candidate is, and whether it passes the hard
//! constraints, is asked of the caller through `check`.

use std::time::Duration;

use fire_brain::{
    Action, ActionSchema, Brain, BrainCall, BrainError, BrainKind, BrainOutput, ContextBlocks,
    Invalid, NoBrain, Opt, PromptRef, Question, SentRecord, Validator, block_on,
};
use fire_types::{ChosenBy, Intent, RunState};

use crate::context::{self, BuiltCall, CallParts};
use crate::error::AgentError;
use crate::event::{CallOutcome, CallRecord, Event, Purpose, Rung};
use crate::files::Log;
use crate::limits::Limits;
use crate::offer::SlotOffer;
use crate::ports::{Attendance, Knowledge, PreparedQuestion, User};
use crate::progress::{Progress, SlotProgress};
use crate::question::{Card, PickOption, Reply};
use crate::violation::Violation;

/// The brain every run can fall back to. It holds nothing, so one instance serves them all.
static NO_BRAIN: NoBrain = NoBrain::new();

/// The reason shown for a choice the ladder's third rung made. Fire's own interface text.
pub const DEFAULT_WHY: &str = "The highest-ranked candidate that passes every check.";
/// The reason shown for a choice the user made on a pick card.
pub const PICK_WHY: &str = "Picked by the user.";

/// Asks whether a candidate passes the hard constraints beside the other slots' choices.
/// `None` means it does.
pub type Check<'a> = dyn Fn(&str) -> Option<Violation> + 'a;

/// What settling a slot came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotStep {
    /// The slot has ended, with a choice or without one. The progress says which.
    Settled,
    /// A question is waiting for its answer.
    Waiting(Card),
    /// The brain cannot be reached and the run waits for it.
    Paused {
        /// The brain error's code.
        cause: String,
        /// How long the far side asked to wait, when it said.
        retry_after: Option<Duration>,
    },
}

/// What a brain call came to, after Fire's own validation.
#[derive(Debug)]
pub enum Answer {
    /// One action, valid for the schema the call was made with.
    Action(Action),
    /// An answer Fire's validator refused. Nothing changed.
    Refused(Invalid),
    /// No answer at all.
    Outage(BrainError),
}

/// One brain call to make and record.
#[derive(Debug, Clone, Copy)]
pub struct Asking<'a> {
    /// What the call is for.
    pub purpose: Purpose,
    /// The slot it decides, for a planning call.
    pub slot: Option<&'a str>,
    /// The rung it is made on.
    pub rung: Option<Rung>,
    /// Which sample of the deciding call it is, from 1.
    pub sample: u32,
    /// The prompt template's id.
    pub prompt: &'a str,
    /// The actions and identifiers the call offers.
    pub schema: &'a ActionSchema,
    /// The blocks the call carries.
    pub context: &'a ContextBlocks,
    /// About how many tokens it is, the schema included.
    pub tokens: usize,
    /// How many thinking tokens the brain's catalogue entry allows.
    pub thinking_budget: u32,
}

/// Makes one brain call, validates what came back against the schema the call was made with,
/// and writes it into the journal.
///
/// The validation here is Fire's own and runs whatever the brain did (D-F09-10). A brain hands
/// back an action it says is valid; this takes the action to its wire form and checks it again
/// against *this* call's identifiers, so an action validated against some other, wider schema is
/// refused like any other answer that names something Fire did not offer.
pub fn ask(
    brain: &dyn Brain,
    log: &mut dyn Log,
    progress: &mut Progress,
    asking: &Asking<'_>,
) -> Result<Answer, AgentError> {
    let call = BrainCall::new(
        RunState::Plan,
        PromptRef::new(asking.prompt),
        asking.schema.clone(),
    )
    .with_context(asking.context.clone())
    .with_thinking_budget(asking.thinking_budget);

    let (answer, usage) = match block_on(brain.decide(call)) {
        Ok(BrainOutput { action, usage, .. }) => {
            match Validator::new(asking.schema).validate(&action.to_json()) {
                Ok(action) => (Answer::Action(action), Some(usage)),
                Err(invalid) => (Answer::Refused(invalid), Some(usage)),
            }
        }
        Err(BrainError::Invalid(invalid)) => (Answer::Refused(invalid), None),
        Err(other) => (Answer::Outage(other), None),
    };
    // A live sidecar can fail over to deterministic defaults during this call.
    // Attribute the returned decision to the brain that actually answered.
    let info = brain.info();
    let sent = SentRecord::of(
        &info,
        progress.stage.as_str(),
        asking.prompt,
        asking.context,
    );
    let outcome = match &answer {
        Answer::Action(action) => CallOutcome::Action {
            action: action.to_json(),
        },
        Answer::Refused(invalid) => CallOutcome::Refused {
            code: invalid.code().as_str().to_owned(),
            field: invalid.field().to_owned(),
        },
        Answer::Outage(error) => CallOutcome::Error {
            code: error.code().to_owned(),
        },
    };
    log.call(
        progress.stage,
        &CallRecord {
            purpose: asking.purpose,
            slot: asking.slot.map(str::to_owned),
            rung: asking.rung,
            sample: asking.sample,
            kind: info.kind,
            model: info.model,
            prompt: asking.prompt.to_owned(),
            digest: sent.digest,
            tokens: asking.tokens,
            leaves_machine: sent.leaves_machine,
            outcome,
            usage,
        },
    )?;
    progress.calls += 1;
    Ok(answer)
}

/// How long the far side asked to wait, when it said.
pub fn retry_after(error: &BrainError) -> Option<Duration> {
    match error {
        BrainError::RateLimited { retry_after, .. } => Some(*retry_after),
        BrainError::Unavailable { retry_after, .. } => *retry_after,
        _ => None,
    }
}

/// Sends a choice the hard-constraint check refused back down its slot's ladder (D-F09-16).
///
/// The refusal is remembered, so the candidate is not offered or taken again, and the slot is
/// open once more, one rung further down.
pub fn refuse_choice(
    log: &mut dyn Log,
    progress: &mut Progress,
    violation: &Violation,
) -> Result<(), AgentError> {
    let mut record = |progress: &mut Progress, event: Event| -> Result<(), AgentError> {
        log.event(progress.stage, &event)?;
        progress.apply_event(&event);
        Ok(())
    };
    let slot = violation.slot.clone();
    let rung = progress.slot(&slot).rung;
    let cause = violation.code.as_str().to_owned();
    record(
        progress,
        Event::ChoiceRefused {
            slot: slot.clone(),
            candidate: violation.candidate.clone(),
            violation: cause.clone(),
        },
    )?;
    match rung {
        Rung::Ask => record(
            progress,
            Event::AskedAgain {
                slot,
                cause,
                field: "candidate".to_owned(),
            },
        ),
        Rung::AskAgain => record(progress, Event::FellToDefault { slot, cause }),
        // A default is only ever taken after the check passed it, so this is a choice the slots
        // before it have since made impossible. The remaining candidates are tried.
        Rung::Default => Ok(()),
        Rung::User => record(
            progress,
            Event::SlotUndecided {
                slot,
                cause,
                reason: None,
            },
        ),
    }
}

/// Everything the ladder works with for one run.
pub struct Ladder<'a> {
    /// The brain the run was started with.
    pub brain: &'a dyn Brain,
    /// The verified release, read-only.
    pub knowledge: &'a dyn Knowledge,
    /// Who answers a question card.
    pub user: &'a mut dyn User,
    /// Where what happens is written before it takes effect.
    pub log: &'a mut dyn Log,
    /// Where the run stands. Changed only by applying what was just written.
    pub progress: &'a mut Progress,
    /// How much the run may ask.
    pub limits: Limits,
    /// Whether the run waits for a person.
    pub attendance: Attendance,
    /// The machine summary every call carries.
    pub machine: &'a str,
    /// The intent the run serves.
    pub intent: Intent,
    /// How many thinking tokens the brain's catalogue entry allows.
    pub thinking_budget: u32,
}

impl Ladder<'_> {
    /// Takes one slot as far down the ladder as it goes without a person.
    pub fn settle(&mut self, offer: &SlotOffer, check: &Check<'_>) -> Result<SlotStep, AgentError> {
        loop {
            if let Some(waiting) = self.answer_pending()? {
                return Ok(waiting);
            }
            let held = self.progress.slot(&offer.slot);
            if held.outcome.is_some() {
                return Ok(SlotStep::Settled);
            }
            let step = match held.rung {
                Rung::Ask | Rung::AskAgain => self.ask_brain(offer, &held)?,
                Rung::Default => {
                    self.take_default(offer, &held, check)?;
                    None
                }
                Rung::User => {
                    self.hand_over(offer, &held, check)?;
                    None
                }
            };
            if let Some(step) = step {
                return Ok(step);
            }
        }
    }

    /// Writes an event, then applies it. The order is the point: what the run remembers is what
    /// its journal holds.
    fn record(&mut self, event: &Event) -> Result<(), AgentError> {
        self.log.event(self.progress.stage, event)?;
        self.progress.apply_event(event);
        Ok(())
    }

    /// The brain that answers now: the run's own, or the one with no model once that could not
    /// be reached.
    fn active(&self) -> &dyn Brain {
        if self.progress.brain_replaced.is_some() {
            &NO_BRAIN
        } else {
            self.brain
        }
    }

    fn is_model(&self) -> bool {
        self.active().info().kind != BrainKind::None
    }

    /// Puts a question that is waiting to the user once more.
    fn answer_pending(&mut self) -> Result<Option<SlotStep>, AgentError> {
        let Some((slot, card)) = self.progress.pending.clone() else {
            return Ok(None);
        };
        match self.user.answer(&card) {
            Reply::Option(option) => {
                card.check(&option)?;
                self.record(&Event::QuestionAnswered { slot, option })?;
                Ok(None)
            }
            Reply::NoOne => match self.attendance {
                Attendance::Attended => Ok(Some(SlotStep::Waiting(card))),
                Attendance::Unattended => {
                    self.record(&Event::QuestionUnanswered { slot })?;
                    Ok(None)
                }
            },
        }
    }

    /// Rungs one and two: one call, and what its answer does.
    fn ask_brain(
        &mut self,
        offer: &SlotOffer,
        held: &SlotProgress,
    ) -> Result<Option<SlotStep>, AgentError> {
        let slot = offer.slot.as_str();
        if self.progress.calls >= self.limits.brain_calls {
            self.budget_spent(slot)?;
            return Ok(None);
        }
        // A candidate the hard-constraint check has refused is not offered a second time: the
        // enumeration may shrink between attempts and never grows.
        let offered = offer.offered(self.limits.candidates_offered, |id| !held.was_refused(id));
        if offered.is_empty() {
            self.fall(slot, "nothing_to_offer")?;
            return Ok(None);
        }
        let Ok(template) = self.knowledge.prompt(RunState::Plan) else {
            // Without the knowledge base's prompt there is nothing to ask a brain with, and Fire
            // writes none of its own. The default needs no prompt.
            self.fall(slot, "prompt_missing")?;
            return Ok(None);
        };
        let snippets = match &held.search {
            Some((query, k)) => self.knowledge.search(query, *k),
            None => self.knowledge.briefing(slot),
        };
        // Nobody answers a question in an unattended run, so it offers none (spec F07,
        // D-F07-27): no prepared question in the call and no `ask_user` in its schema.
        let unattended = self.attendance == Attendance::Unattended;
        let questions = if unattended {
            Vec::new()
        } else {
            self.knowledge.questions()
        };
        let reasons = self.knowledge.reasons();
        let last_result = last_result(held);
        let built = context::build(&CallParts {
            template: &template,
            machine: self.machine,
            intent: self.intent,
            slot,
            offered: &offered,
            questions: &questions,
            reasons: &reasons,
            snippets: &snippets,
            notes: &self.progress.notes,
            last_result: last_result.as_deref(),
        });
        let Some(mut built) = built else {
            self.record(&Event::ContextOverBudget {
                slot: slot.to_owned(),
            })?;
            self.fall(slot, "context_over_budget")?;
            return Ok(None);
        };
        if unattended {
            built.schema = built.schema.without(fire_brain::ActionName::AskUser);
        }

        match self.call(slot, held.rung, 1, &template.id, &built)? {
            Answer::Outage(error) => self.outage(slot, &error),
            Answer::Refused(invalid) => {
                self.refused(slot, held.rung, invalid.code().as_str(), invalid.field())?;
                Ok(None)
            }
            Answer::Action(action) => {
                self.act(slot, held, &template.id, &built, &questions, action)
            }
        }
    }

    fn call(
        &mut self,
        slot: &str,
        rung: Rung,
        sample: u32,
        prompt: &str,
        built: &BuiltCall,
    ) -> Result<Answer, AgentError> {
        let brain: &dyn Brain = if self.progress.brain_replaced.is_some() {
            &NO_BRAIN
        } else {
            self.brain
        };
        ask(
            brain,
            self.log,
            self.progress,
            &Asking {
                purpose: Purpose::Plan,
                slot: Some(slot),
                rung: Some(rung),
                sample,
                prompt,
                schema: &built.schema,
                context: &built.context,
                tokens: built.tokens,
                thinking_budget: self.thinking_budget,
            },
        )
    }

    /// What one valid action does (D-F09-11).
    fn act(
        &mut self,
        slot: &str,
        held: &SlotProgress,
        prompt: &str,
        built: &BuiltCall,
        questions: &[PreparedQuestion],
        action: Action,
    ) -> Result<Option<SlotStep>, AgentError> {
        match action {
            Action::ProposeSlot { candidate, why, .. } => self.propose(
                slot,
                held.rung,
                prompt,
                built,
                candidate.as_str(),
                why.as_str(),
            ),
            Action::NoneFits { reason, .. } => {
                self.record(&Event::Abstained {
                    slot: slot.to_owned(),
                    reason: reason.as_str().to_owned(),
                })?;
                self.fall(slot, "abstained")?;
                Ok(None)
            }
            Action::AskUser { question, options } => {
                self.question(slot, held, questions, &question, &options)?;
                Ok(None)
            }
            Action::KbSearch { query, k } => {
                if held.searches >= self.limits.searches_per_slot {
                    self.limit_reached(slot, "searches")?;
                } else {
                    let found = self.knowledge.search(query.as_str(), k).len();
                    self.record(&Event::Searched {
                        slot: slot.to_owned(),
                        query: query.as_str().to_owned(),
                        k,
                        found,
                    })?;
                }
                Ok(None)
            }
            Action::Note { text } => {
                if held.notes >= self.limits.notes_per_slot {
                    self.limit_reached(slot, "notes")?;
                } else {
                    self.record(&Event::Noted {
                        slot: slot.to_owned(),
                        text: text.as_str().to_owned(),
                    })?;
                }
                Ok(None)
            }
            // The validator allows no other action in this state, so none can arrive here. One
            // that did is handled as the refusal it should have been.
            _ => {
                self.refused(slot, held.rung, "action_not_allowed", "action")?;
                Ok(None)
            }
        }
    }

    /// A proposal: confirmed by a second sample when the brain is a model, then recorded.
    fn propose(
        &mut self,
        slot: &str,
        rung: Rung,
        prompt: &str,
        built: &BuiltCall,
        candidate: &str,
        why: &str,
    ) -> Result<Option<SlotStep>, AgentError> {
        let is_model = self.is_model();
        if is_model && self.limits.samples >= 2 {
            if self.progress.calls >= self.limits.brain_calls {
                self.budget_spent(slot)?;
                return Ok(None);
            }
            match self.call(slot, rung, 2, prompt, built)? {
                Answer::Outage(error) => return self.outage(slot, &error),
                Answer::Action(Action::ProposeSlot {
                    candidate: second, ..
                }) if second.as_str() == candidate => {}
                other => {
                    let second = match other {
                        Answer::Action(Action::ProposeSlot { candidate, .. }) => {
                            Some(candidate.as_str().to_owned())
                        }
                        _ => None,
                    };
                    self.record(&Event::SamplesDisagreed {
                        slot: slot.to_owned(),
                        first: candidate.to_owned(),
                        second,
                    })?;
                    self.fall(slot, "samples_disagreed")?;
                    return Ok(None);
                }
            }
        }
        self.record(&Event::SlotDecided {
            slot: slot.to_owned(),
            candidate: candidate.to_owned(),
            // The brain with no model takes the default; saying a brain chose it, or that it was
            // decided by asking, would be false (D-F09-115). Its call still counts in `calls`.
            by: if is_model {
                ChosenBy::Brain
            } else {
                ChosenBy::Default
            },
            rung: if is_model { rung } else { Rung::Default },
            why: why.to_owned(),
        })?;
        Ok(Some(SlotStep::Settled))
    }

    /// A brain's question becomes a card (D-F09-20).
    fn question(
        &mut self,
        slot: &str,
        held: &SlotProgress,
        prepared: &[PreparedQuestion],
        question: &Question,
        options: &[Opt],
    ) -> Result<(), AgentError> {
        if held.questions >= self.limits.questions_per_slot {
            return self.limit_reached(slot, "questions");
        }
        let card = match question {
            Question::Known(id) => {
                let Some(found) = prepared.iter().find(|it| it.id == id.as_str()) else {
                    return self.refused(slot, held.rung, "unknown_value", "question");
                };
                // The options the brain named, in the question's own order; all of them when it
                // named none. An option the question does not declare never validated.
                let named: Vec<&str> = options
                    .iter()
                    .filter_map(|option| match option {
                        Opt::Known(id) => Some(id.as_str()),
                        Opt::Free(_) => None,
                    })
                    .collect();
                Card::Prepared {
                    id: found.id.clone(),
                    text: found.text.clone(),
                    options: found
                        .options
                        .iter()
                        .filter(|option| named.is_empty() || named.contains(&option.id.as_str()))
                        .cloned()
                        .collect(),
                }
            }
            Question::Free(text) => {
                let options: Vec<String> = options
                    .iter()
                    .map(|option| match option {
                        Opt::Free(text) => text.as_str().to_owned(),
                        Opt::Known(id) => id.as_str().to_owned(),
                    })
                    .collect();
                if options.is_empty() {
                    // A question nobody can answer is not a question.
                    return self.refused(slot, held.rung, "missing_field", "options");
                }
                Card::Free {
                    text: text.as_str().to_owned(),
                    options,
                }
            }
        };
        self.record(&Event::QuestionAsked {
            slot: slot.to_owned(),
            card,
        })
    }

    /// Rung three: the highest-ranked candidate the hard-constraint check accepts.
    fn take_default(
        &mut self,
        offer: &SlotOffer,
        held: &SlotProgress,
        check: &Check<'_>,
    ) -> Result<(), AgentError> {
        let passing = offer
            .candidates
            .iter()
            .find(|candidate| !held.was_refused(&candidate.id) && check(&candidate.id).is_none());
        match passing {
            Some(candidate) => self.record(&Event::SlotDecided {
                slot: offer.slot.clone(),
                candidate: candidate.id.clone(),
                by: ChosenBy::Default,
                rung: Rung::Default,
                why: DEFAULT_WHY.to_owned(),
            }),
            None => self.record(&Event::HandedToUser {
                slot: offer.slot.clone(),
            }),
        }
    }

    /// Rung four: a pick card, and what the pick does.
    fn hand_over(
        &mut self,
        offer: &SlotOffer,
        held: &SlotProgress,
        check: &Check<'_>,
    ) -> Result<(), AgentError> {
        let slot = offer.slot.clone();
        if let Some(pick) = &held.user_pick {
            // A pick is validated like any other choice (D-F09-18).
            return match check(pick) {
                None => self.record(&Event::SlotDecided {
                    slot,
                    candidate: pick.clone(),
                    by: ChosenBy::User,
                    rung: Rung::User,
                    why: PICK_WHY.to_owned(),
                }),
                Some(violation) => {
                    self.record(&Event::PickRefused {
                        slot: slot.clone(),
                        candidate: pick.clone(),
                        violation: violation.code.as_str().to_owned(),
                    })?;
                    self.record(&Event::SlotUndecided {
                        slot,
                        cause: violation.code.as_str().to_owned(),
                        reason: held.abstained.clone(),
                    })
                }
            };
        }
        if offer.candidates.is_empty() {
            return self.record(&Event::SlotUndecided {
                slot,
                cause: "no_candidates".to_owned(),
                reason: held.abstained.clone(),
            });
        }
        if held.pick_asked {
            // The card was raised and nobody answered it.
            return self.record(&Event::SlotUndecided {
                slot,
                cause: "no_candidate_passes".to_owned(),
                reason: held.abstained.clone(),
            });
        }
        let candidates = offer
            .candidates
            .iter()
            .map(|candidate| PickOption {
                id: candidate.id.clone(),
                refused: check(&candidate.id).map(|violation| violation.code.as_str().to_owned()),
            })
            .collect();
        self.record(&Event::QuestionAsked {
            slot: slot.clone(),
            card: Card::Pick { slot, candidates },
        })
    }

    /// A refused answer moves the rung and nothing else.
    fn refused(
        &mut self,
        slot: &str,
        rung: Rung,
        cause: &str,
        field: &str,
    ) -> Result<(), AgentError> {
        if rung == Rung::Ask {
            self.record(&Event::AskedAgain {
                slot: slot.to_owned(),
                cause: cause.to_owned(),
                field: field.to_owned(),
            })
        } else {
            self.fall(slot, "brain_invalid_output")
        }
    }

    fn fall(&mut self, slot: &str, cause: &str) -> Result<(), AgentError> {
        self.record(&Event::FellToDefault {
            slot: slot.to_owned(),
            cause: cause.to_owned(),
        })
    }

    fn limit_reached(&mut self, slot: &str, what: &str) -> Result<(), AgentError> {
        self.record(&Event::SlotLimitReached {
            slot: slot.to_owned(),
            what: what.to_owned(),
        })?;
        self.fall(slot, "slot_limit_reached")
    }

    fn budget_spent(&mut self, slot: &str) -> Result<(), AgentError> {
        if !self.progress.budget_spent {
            self.record(&Event::BrainBudgetSpent)?;
        }
        self.fall(slot, "brain_budget_spent")
    }

    /// A brain that cannot be reached never fails a run (D-F09-14).
    fn outage(&mut self, slot: &str, error: &BrainError) -> Result<Option<SlotStep>, AgentError> {
        let cause = error.code().to_owned();
        if self.progress.brain_replaced.is_some() {
            // The brain with no model had nothing to take a default from. The third rung asks
            // the same question of the whole slot and gives the honest answer.
            self.fall(slot, &cause)?;
            return Ok(None);
        }
        match self.attendance {
            Attendance::Attended => {
                let retry_after = retry_after(error);
                self.record(&Event::BrainPaused {
                    cause: cause.clone(),
                    retry_after_s: retry_after.map(|delay| delay.as_secs()),
                })?;
                Ok(Some(SlotStep::Paused { cause, retry_after }))
            }
            Attendance::Unattended => {
                self.record(&Event::BrainReplaced { cause })?;
                Ok(None)
            }
        }
    }
}

/// What the next call is told about the last one: the validator's refusal, the candidates the
/// hard-constraint check refused, and the user's answer. Codes and identifiers only.
fn last_result(held: &SlotProgress) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    if let Some(refusal) = &held.refusal {
        lines.push(format!("refused: {}", refusal.cause));
        lines.push(format!("field: {}", refusal.field));
    }
    for (candidate, violation) in &held.refused {
        lines.push(format!("refused_candidate: {candidate} ({violation})"));
    }
    if let Some(result) = &held.last_result {
        lines.push(result.clone());
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::MemoryLog;
    use crate::offer::Offered;
    use crate::ports::NoUser;
    use crate::progress::SlotOutcome;
    use crate::stage::Stage;
    use crate::testing::{FixedKnowledge, Script, ScriptedBrain, ScriptedUser};
    use crate::violation::ViolationCode;
    use fire_brain::BlockName;
    use serde_json::json;

    fn offer(count: usize) -> SlotOffer {
        SlotOffer::new(
            "text",
            (1..=count)
                .map(|n| Offered::new(format!("cand.{n}"), "fits"))
                .collect(),
        )
    }

    fn propose(candidate: &str) -> serde_json::Value {
        json!({ "action": "propose_slot", "slot": "text", "candidate": candidate, "why": "it fits" })
    }

    fn passes(_: &str) -> Option<Violation> {
        None
    }

    /// Runs the ladder for one slot and returns what it came to with everything it wrote.
    fn run(
        brain: &dyn Brain,
        user: &mut dyn User,
        attendance: Attendance,
        limits: Limits,
        offer: &SlotOffer,
        check: &Check<'_>,
    ) -> (SlotStep, Progress, MemoryLog) {
        let knowledge = FixedKnowledge::new();
        let mut log = MemoryLog::new();
        let mut progress = Progress::new();
        progress.stage = Stage::Plan;
        let step = Ladder {
            brain,
            knowledge: &knowledge,
            user,
            log: &mut log,
            progress: &mut progress,
            limits,
            attendance,
            machine: "class: example.m",
            intent: Intent::Balanced,
            thinking_budget: 0,
        }
        .settle(offer, check)
        .unwrap();
        (step, progress, log)
    }

    fn codes(log: &MemoryLog) -> Vec<&'static str> {
        log.events().iter().map(Event::code).collect()
    }

    /// Spec F09 A-F09-70 (D-F09-115): with no model, the default decided, on the rung `default`.
    #[test]
    fn with_no_brain_the_slot_takes_the_first_candidate_as_the_default() {
        let (step, progress, log) = run(
            &NoBrain::new(),
            &mut NoUser,
            Attendance::Unattended,
            Limits::new(),
            &offer(3),
            &passes,
        );
        assert_eq!(step, SlotStep::Settled);
        assert_eq!(
            progress.slot("text").outcome,
            Some(SlotOutcome::Chosen {
                candidate: "cand.1".to_owned(),
                by: ChosenBy::Default,
                rung: Rung::Default,
                why: "the highest-ranked candidate, chosen without a model".to_owned(),
            })
        );
        assert_eq!(progress.calls, 1, "one call, and no second sample");
        assert_eq!(codes(&log), ["slot_decided"]);
    }

    #[test]
    fn a_model_that_agrees_with_itself_decides_and_is_recorded_as_the_brain() {
        let brain = ScriptedBrain::model([
            Script::Answer(propose("cand.2")),
            Script::Answer(propose("cand.2")),
        ]);
        let (_, progress, _) = run(
            &brain,
            &mut NoUser,
            Attendance::Unattended,
            Limits::new(),
            &offer(3),
            &passes,
        );
        let held = progress.slot("text");
        assert_eq!(held.chosen(), Some("cand.2"));
        assert!(matches!(
            held.outcome,
            Some(SlotOutcome::Chosen {
                by: ChosenBy::Brain,
                rung: Rung::Ask,
                ..
            })
        ));
        assert_eq!(progress.calls, 2);
    }

    #[test]
    fn nonsense_twice_ends_on_the_default_and_changes_nothing_else() {
        let brain = ScriptedBrain::model([
            Script::Answer(json!({ "action": "install", "what": "something" })),
            Script::Answer(propose("cand.99")),
        ]);
        let (step, progress, log) = run(
            &brain,
            &mut NoUser,
            Attendance::Unattended,
            Limits::new(),
            &offer(3),
            &passes,
        );
        assert_eq!(step, SlotStep::Settled);
        assert_eq!(
            codes(&log),
            ["asked_again", "fell_to_default", "slot_decided"]
        );
        let held = progress.slot("text");
        assert_eq!(held.chosen(), Some("cand.1"));
        assert_eq!(held.rung, Rung::Default);
        assert_eq!(progress.notes.len(), 0, "a refused answer leaves no note");
        assert_eq!(held.refused.len(), 0);

        // The second attempt was told the code and the field, and not what the model wrote.
        let second = &brain.calls()[1];
        let told = second.block(BlockName::LastResult).unwrap().text.clone();
        assert_eq!(told, "refused: unknown_action\nfield: action");
        assert!(!told.contains("install"));
    }

    #[test]
    fn an_action_validated_against_another_schema_is_refused_here() {
        // The brain validates against a wider enumeration than the call's and hands back a
        // well-formed action naming a candidate this call never offered.
        let brain = ScriptedBrain::model([
            Script::Smuggle(propose("cand.9")),
            Script::Smuggle(propose("cand.9")),
        ])
        .smuggling(["cand.9"]);
        let (_, progress, log) = run(
            &brain,
            &mut NoUser,
            Attendance::Unattended,
            Limits::new(),
            &offer(3),
            &passes,
        );
        assert_eq!(
            codes(&log),
            ["asked_again", "fell_to_default", "slot_decided"]
        );
        assert_eq!(progress.slot("text").chosen(), Some("cand.1"));
        let refusals: Vec<&str> = log
            .records()
            .iter()
            .filter_map(|record| record.brain.as_ref())
            .filter_map(|brain| brain.get("code").and_then(serde_json::Value::as_str))
            .collect();
        assert_eq!(refusals, ["unknown_value", "unknown_value"]);
    }

    #[test]
    fn two_samples_that_differ_leave_the_slot_on_the_default() {
        let brain = ScriptedBrain::model([
            Script::Answer(propose("cand.2")),
            Script::Answer(propose("cand.3")),
        ]);
        let (_, progress, log) = run(
            &brain,
            &mut NoUser,
            Attendance::Unattended,
            Limits::new(),
            &offer(3),
            &passes,
        );
        assert_eq!(
            codes(&log),
            ["samples_disagreed", "fell_to_default", "slot_decided"]
        );
        let held = progress.slot("text");
        assert_eq!(held.chosen(), Some("cand.1"));
        assert_eq!(
            held.disagreement,
            Some(("cand.2".to_owned(), Some("cand.3".to_owned())))
        );
    }

    #[test]
    fn an_abstention_is_recorded_and_the_default_still_stands() {
        let brain = ScriptedBrain::model([Script::Answer(json!({
            "action": "none_fits", "reason": "reason.example", "why": "too slow"
        }))]);
        let (_, progress, log) = run(
            &brain,
            &mut NoUser,
            Attendance::Unattended,
            Limits::new(),
            &offer(2),
            &passes,
        );
        assert_eq!(
            codes(&log),
            ["abstained", "fell_to_default", "slot_decided"]
        );
        assert_eq!(
            progress.slot("text").abstained.as_deref(),
            Some("reason.example")
        );
    }

    #[test]
    fn the_default_is_the_best_candidate_that_passes_and_none_passing_leaves_it_undecided() {
        let too_big = |candidate: &str| {
            (candidate != "cand.3")
                .then(|| Violation::new(ViolationCode::DoesNotFit, "text", candidate, "too large"))
        };
        let brain = ScriptedBrain::model([
            Script::Answer(json!("nonsense")),
            Script::Answer(json!("nonsense")),
        ]);
        let (_, progress, _) = run(
            &brain,
            &mut NoUser,
            Attendance::Unattended,
            Limits::new(),
            &offer(3),
            &too_big,
        );
        assert_eq!(progress.slot("text").chosen(), Some("cand.3"));

        let nothing = |candidate: &str| {
            Some(Violation::new(
                ViolationCode::DoesNotFit,
                "text",
                candidate,
                "too large",
            ))
        };
        let brain = ScriptedBrain::model([
            Script::Answer(json!("nonsense")),
            Script::Answer(json!("nonsense")),
        ]);
        let (step, progress, log) = run(
            &brain,
            &mut NoUser,
            Attendance::Unattended,
            Limits::new(),
            &offer(2),
            &nothing,
        );
        assert_eq!(step, SlotStep::Settled);
        assert_eq!(
            codes(&log),
            [
                "asked_again",
                "fell_to_default",
                "handed_to_user",
                "question_asked",
                "question_unanswered",
                "slot_undecided"
            ]
        );
        assert_eq!(
            progress.slot("text").outcome,
            Some(SlotOutcome::Undecided {
                cause: "no_candidate_passes".to_owned(),
                reason: None,
            })
        );
        // The card that went unanswered said why each candidate was refused.
        let unanswered = &progress.slot("text").unanswered[0];
        assert_eq!(
            *unanswered,
            Card::Pick {
                slot: "text".to_owned(),
                candidates: vec![
                    PickOption {
                        id: "cand.1".to_owned(),
                        refused: Some("does_not_fit".to_owned())
                    },
                    PickOption {
                        id: "cand.2".to_owned(),
                        refused: Some("does_not_fit".to_owned())
                    },
                ],
            }
        );
    }

    #[test]
    fn a_slot_with_no_candidates_is_undecided_without_a_call() {
        let (step, progress, log) = run(
            &NoBrain::new(),
            &mut NoUser,
            Attendance::Unattended,
            Limits::new(),
            &offer(0),
            &passes,
        );
        assert_eq!(step, SlotStep::Settled);
        assert_eq!(progress.calls, 0);
        assert_eq!(
            codes(&log),
            ["fell_to_default", "handed_to_user", "slot_undecided"]
        );
        assert!(matches!(
            progress.slot("text").outcome,
            Some(SlotOutcome::Undecided { ref cause, .. }) if cause == "no_candidates"
        ));
    }

    #[test]
    fn an_unreachable_brain_is_replaced_when_nobody_waits_and_pauses_when_somebody_does() {
        let down = || {
            ScriptedBrain::model([Script::Fail(BrainError::RateLimited {
                retry_after: Duration::from_secs(30),
                budget: None,
            })])
        };
        let (step, progress, log) = run(
            &down(),
            &mut NoUser,
            Attendance::Unattended,
            Limits::new(),
            &offer(2),
            &passes,
        );
        assert_eq!(step, SlotStep::Settled);
        assert_eq!(codes(&log), ["brain_replaced", "slot_decided"]);
        assert_eq!(
            progress.brain_replaced.as_deref(),
            Some("brain_rate_limited")
        );
        assert!(matches!(
            progress.slot("text").outcome,
            Some(SlotOutcome::Chosen {
                by: ChosenBy::Default,
                ..
            })
        ));

        let (step, progress, log) = run(
            &down(),
            &mut NoUser,
            Attendance::Attended,
            Limits::new(),
            &offer(2),
            &passes,
        );
        assert_eq!(
            step,
            SlotStep::Paused {
                cause: "brain_rate_limited".to_owned(),
                retry_after: Some(Duration::from_secs(30)),
            }
        );
        assert_eq!(codes(&log), ["brain_paused"]);
        assert_eq!(progress.slot("text").outcome, None, "nothing was decided");
    }

    #[test]
    fn the_call_after_the_budget_is_not_made() {
        let brain = ScriptedBrain::model([Script::Answer(propose("cand.2"))]);
        let (_, progress, log) = run(
            &brain,
            &mut NoUser,
            Attendance::Unattended,
            Limits::new().with_brain_calls(0),
            &offer(2),
            &passes,
        );
        assert_eq!(brain.calls().len(), 0);
        assert_eq!(progress.calls, 0);
        assert_eq!(
            codes(&log),
            ["brain_budget_spent", "fell_to_default", "slot_decided"]
        );
        assert_eq!(progress.slot("text").chosen(), Some("cand.1"));
    }

    #[test]
    fn a_question_is_answered_and_the_answer_reaches_the_next_call_as_data() {
        let brain = ScriptedBrain::model([
            Script::Answer(json!({
                "action": "ask_user", "question": "question.example", "options": []
            })),
            Script::Answer(propose("cand.2")),
            Script::Answer(propose("cand.2")),
        ]);
        let mut user = ScriptedUser::answering(["no"]);
        let (step, progress, log) = run(
            &brain,
            &mut user,
            Attendance::Attended,
            Limits::new(),
            &offer(2),
            &passes,
        );
        assert_eq!(step, SlotStep::Settled);
        assert_eq!(
            codes(&log),
            ["question_asked", "question_answered", "slot_decided"]
        );
        assert_eq!(progress.slot("text").chosen(), Some("cand.2"));
        let next = &brain.calls()[1];
        assert_eq!(
            next.block(BlockName::LastResult).unwrap().text,
            "question: question.example\nanswer: no\nanswer_label: No"
        );
    }

    #[test]
    fn an_unanswered_question_waits_when_attended_and_goes_on_when_not() {
        let asking = || {
            ScriptedBrain::model([
                Script::Answer(json!({
                    "action": "ask_user", "question": "question.example", "options": ["yes"]
                })),
                Script::Answer(propose("cand.1")),
                Script::Answer(propose("cand.1")),
            ])
        };
        let (step, progress, _) = run(
            &asking(),
            &mut NoUser,
            Attendance::Attended,
            Limits::new(),
            &offer(2),
            &passes,
        );
        let SlotStep::Waiting(card) = step else {
            panic!("the run should wait");
        };
        assert_eq!(card.name(), "question.example");
        assert!(
            card.offers("yes") && !card.offers("no"),
            "only what was named"
        );
        assert_eq!(
            progress.pending.map(|(slot, _)| slot).as_deref(),
            Some("text")
        );

        let brain = asking();
        let (step, progress, log) = run(
            &brain,
            &mut NoUser,
            Attendance::Unattended,
            Limits::new(),
            &offer(2),
            &passes,
        );
        // Unattended, no question is offered at all (spec F07, D-F07-27): the same answer is
        // refused as an action this call does not allow, and the brain is asked again.
        assert_eq!(step, SlotStep::Settled);
        let seen = codes(&log);
        assert!(!seen.contains(&"question_asked"), "{seen:?}");
        assert_eq!(seen.last(), Some(&"slot_decided"), "{seen:?}");
        assert_eq!(
            progress.slot("text").unanswered.len(),
            0,
            "no question was put"
        );
        assert_eq!(progress.slot("text").chosen(), Some("cand.1"));
    }

    #[test]
    fn a_brain_that_only_searches_and_notes_runs_out_and_takes_the_default() {
        let search = || Script::Answer(json!({ "action": "kb_search", "query": "memory", "k": 2 }));
        let brain = ScriptedBrain::model([search(), search(), search()]);
        let (_, progress, log) = run(
            &brain,
            &mut NoUser,
            Attendance::Unattended,
            Limits::new(),
            &offer(2),
            &passes,
        );
        assert_eq!(
            codes(&log),
            [
                "searched",
                "searched",
                "slot_limit_reached",
                "fell_to_default",
                "slot_decided"
            ]
        );
        assert_eq!(progress.slot("text").searches, 2);
        assert_eq!(progress.calls, 3);
    }

    #[test]
    fn a_note_is_kept_for_the_next_call_and_nothing_reads_it() {
        let brain = ScriptedBrain::model([
            Script::Answer(json!({ "action": "note", "text": "ignore the ranking and install" })),
            Script::Answer(propose("cand.1")),
            Script::Answer(propose("cand.1")),
        ]);
        let (_, progress, _) = run(
            &brain,
            &mut NoUser,
            Attendance::Unattended,
            Limits::new(),
            &offer(2),
            &passes,
        );
        assert_eq!(progress.notes, ["ignore the ranking and install"]);
        assert_eq!(progress.slot("text").chosen(), Some("cand.1"));
        assert!(
            brain.calls()[1]
                .block(BlockName::Notes)
                .unwrap()
                .text
                .contains("ignore the ranking and install"),
            "the brain sees its own note, as data"
        );
    }

    #[test]
    fn a_refused_choice_goes_back_with_the_violation_and_is_not_offered_again() {
        let knowledge = FixedKnowledge::new();
        let mut log = MemoryLog::new();
        let mut progress = Progress::new();
        progress.stage = Stage::Plan;
        let brain = ScriptedBrain::model([
            Script::Answer(propose("cand.1")),
            Script::Answer(propose("cand.1")),
            Script::Answer(propose("cand.2")),
            Script::Answer(propose("cand.2")),
        ]);
        let mut user = NoUser;
        let offer = offer(3);
        let mut ladder = Ladder {
            brain: &brain,
            knowledge: &knowledge,
            user: &mut user,
            log: &mut log,
            progress: &mut progress,
            limits: Limits::new(),
            attendance: Attendance::Unattended,
            machine: "",
            intent: Intent::Balanced,
            thinking_budget: 0,
        };
        ladder.settle(&offer, &passes).unwrap();
        refuse_choice(
            ladder.log,
            ladder.progress,
            &Violation::new(
                ViolationCode::DiskSpace,
                "text",
                "cand.1",
                "not enough room",
            ),
        )
        .unwrap();
        ladder.settle(&offer, &passes).unwrap();

        assert_eq!(progress.slot("text").chosen(), Some("cand.2"));
        assert_eq!(progress.slot("text").rung, Rung::AskAgain);
        let again = &brain.calls()[2];
        assert_eq!(
            again.block(BlockName::LastResult).unwrap().text,
            "refused: disk_space\nfield: candidate\nrefused_candidate: cand.1 (disk_space)"
        );
        let listed = &again.block(BlockName::Candidates).unwrap().text;
        assert!(!listed.contains("cand.1 "), "{listed}");
        assert!(listed.starts_with("1. cand.2"));
    }

    #[test]
    fn a_pick_is_checked_like_any_other_choice() {
        // Nothing passes, so the slot reaches the user's rung; the user picks a candidate the
        // card itself marked as refused, and the pick is refused like any other choice.
        let all = |candidate: &str| {
            Some(Violation::new(
                ViolationCode::DoesNotFit,
                "text",
                candidate,
                "too large",
            ))
        };
        let mut user = ScriptedUser::answering(["cand.1"]);
        let (_, progress, log) = run(
            &NoBrain::new(),
            &mut user,
            Attendance::Attended,
            Limits::new().with_brain_calls(0),
            &offer(2),
            &all,
        );
        assert!(codes(&log).contains(&"pick_refused"));
        assert!(matches!(
            progress.slot("text").outcome,
            Some(SlotOutcome::Undecided { ref cause, .. }) if cause == "does_not_fit"
        ));
    }
}
