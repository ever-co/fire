// SPDX-License-Identifier: Apache-2.0
//! Where a run stands, read back from its journal (spec F09, D-F09-23).
//!
//! [`Progress`] is never written. It is a fold over the journal, and the machine keeps it up to
//! date by the one rule that makes resuming trustworthy: **an event is appended to the journal
//! first and applied to the progress second, through the same function a resume uses**. So what a
//! run remembers while it is alive and what it would remember after being killed are the same
//! thing by construction, not by two pieces of code that are meant to agree.

use std::collections::BTreeMap;

use fire_brain::context::NOTES_MAX;
use fire_types::{ChosenBy, Intent, JournalKind, JournalRecord};

use crate::error::AgentError;
use crate::event::{Event, Rung};
use crate::question::{Card, answer_as_data, unanswered_as_data};
use crate::stage::Stage;

/// How a slot ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotOutcome {
    /// The slot has a choice.
    Chosen {
        /// The candidate.
        candidate: String,
        /// Who chose it.
        by: ChosenBy,
        /// On which rung of the ladder.
        rung: Rung,
        /// The reason, in one sentence.
        why: String,
    },
    /// The slot was left without one.
    Undecided {
        /// The code of why.
        cause: String,
        /// The knowledge base's reason, when a brain abstained with one.
        reason: Option<String>,
    },
}

/// What the validator said about a slot's last answer, for the next call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The code of what was refused.
    pub cause: String,
    /// The field or argument it is about.
    pub field: String,
}

/// One slot's place on the ladder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotProgress {
    /// The rung it has reached.
    pub rung: Rung,
    /// How it ended, once it has.
    pub outcome: Option<SlotOutcome>,
    /// What the next call is told about the last answer.
    pub refusal: Option<Refusal>,
    /// Questions the brain has put for this slot.
    pub questions: u32,
    /// Searches the brain has run for this slot.
    pub searches: u32,
    /// Notes the brain has written while deciding this slot.
    pub notes: u32,
    /// What the next call's "last result" block carries: an answer, or that there was none.
    pub last_result: Option<String>,
    /// The brain's latest search, which the next call's snippets come from.
    pub search: Option<(String, u8)>,
    /// The candidates the hard-constraint check refused, with the violation's code.
    pub refused: Vec<(String, String)>,
    /// The knowledge base's reason a brain abstained with.
    pub abstained: Option<String>,
    /// The two candidates two samples named, when they differed.
    pub disagreement: Option<(String, Option<String>)>,
    /// The questions nobody answered.
    pub unanswered: Vec<Card>,
    /// Whether the pick card was raised for this slot.
    pub pick_asked: bool,
    /// The candidate the user picked on that card.
    pub user_pick: Option<String>,
}

impl Default for SlotProgress {
    fn default() -> Self {
        Self {
            rung: Rung::Ask,
            outcome: None,
            refusal: None,
            questions: 0,
            searches: 0,
            notes: 0,
            last_result: None,
            search: None,
            refused: Vec::new(),
            abstained: None,
            disagreement: None,
            unanswered: Vec::new(),
            pick_asked: false,
            user_pick: None,
        }
    }
}

impl SlotProgress {
    /// The candidate the slot has, when it has one.
    pub fn chosen(&self) -> Option<&str> {
        match &self.outcome {
            Some(SlotOutcome::Chosen { candidate, .. }) => Some(candidate),
            _ => None,
        }
    }

    /// Whether the hard-constraint check has refused this candidate for the slot.
    pub fn was_refused(&self, candidate: &str) -> bool {
        self.refused.iter().any(|(held, _)| held == candidate)
    }
}

/// Where a run stands.
// Four facts the journal states independently of one another, not the states of one machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// The stage of the last move.
    pub stage: Stage,
    /// The stage a paused run was in.
    pub paused_from: Option<Stage>,
    /// The hash of the profile the run plans for.
    pub profile_hash: Option<String>,
    /// The release the run reads.
    pub kb_release: Option<u64>,
    /// The intent.
    pub intent: Option<Intent>,
    /// The slots, in the order they are planned.
    pub slot_order: Vec<String>,
    /// Each slot's place on the ladder.
    pub slots: BTreeMap<String, SlotProgress>,
    /// The brain's notes, oldest first, at most ten.
    pub notes: Vec<String>,
    /// Brain calls made so far.
    pub calls: u32,
    /// A question that has been asked and not answered, with the slot it was asked for.
    pub pending: Option<(String, Card)>,
    /// The code of why the brain was replaced by the one with no model, when it was.
    pub brain_replaced: Option<String>,
    /// Whether the check call has validated.
    pub brain_checked: bool,
    /// Whether the run has said that its brain calls are spent.
    pub budget_spent: bool,
    /// Whether a plan has been written since the candidates were last ranked.
    pub plan_written: bool,
    /// Whether the journal says that the review of that plan was written. The file itself is
    /// derived and is written again whenever the review is shown; this only keeps the journal
    /// from saying so twice for one plan.
    pub review_written: bool,
    /// The last pick the hard-constraint check refused: slot, candidate, violation code.
    pub refused_pick: Option<(String, String, String)>,
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            stage: Stage::Welcome,
            paused_from: None,
            profile_hash: None,
            kb_release: None,
            intent: None,
            slot_order: Vec::new(),
            slots: BTreeMap::new(),
            notes: Vec::new(),
            calls: 0,
            pending: None,
            brain_replaced: None,
            brain_checked: false,
            budget_spent: false,
            plan_written: false,
            review_written: false,
            refused_pick: None,
        }
    }
}

impl Progress {
    /// A run that has not moved yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads a whole journal back.
    pub fn fold(records: &[JournalRecord]) -> Result<Self, AgentError> {
        let mut progress = Self::new();
        for record in records {
            progress.apply(record)?;
        }
        Ok(progress)
    }

    /// Applies one journal record.
    pub fn apply(&mut self, record: &JournalRecord) -> Result<(), AgentError> {
        match record.kind {
            JournalKind::Transition => {
                let Some(moved) = record.transition else {
                    return Err(AgentError::UnsupportedJournal {
                        detail: format!("record {} is a transition with no states", record.seq),
                    });
                };
                let unsupported = |state: fire_types::RunState| AgentError::UnsupportedState {
                    state: serde_json::to_value(state)
                        .ok()
                        .and_then(|value| value.as_str().map(str::to_owned))
                        .unwrap_or_default(),
                };
                let from =
                    Stage::from_run_state(moved.from).ok_or_else(|| unsupported(moved.from))?;
                let to = Stage::from_run_state(moved.to).ok_or_else(|| unsupported(moved.to))?;
                self.moved(from, to);
            }
            JournalKind::Brain => self.calls += 1,
            JournalKind::Note => {
                let event = Event::from_outputs(&record.outputs).map_err(|error| {
                    AgentError::UnsupportedJournal {
                        detail: format!("record {}: {error}", record.seq),
                    }
                })?;
                self.apply_event(&event);
            }
            // Steps, results and undo records belong to execution, which this build does not
            // have. A journal that holds one was not written by it.
            JournalKind::Step | JournalKind::Result | JournalKind::Undo => {
                return Err(AgentError::UnsupportedJournal {
                    detail: format!(
                        "record {} is a step of an execution this build cannot continue",
                        record.seq
                    ),
                });
            }
        }
        Ok(())
    }

    /// Records a move of the machine.
    pub fn moved(&mut self, from: Stage, to: Stage) {
        self.paused_from = (to == Stage::PausedBrain).then_some(from);
        self.stage = to;
    }

    /// One slot's place on the ladder. A slot nothing has happened to yet is on the first rung.
    pub fn slot(&self, slot: &str) -> SlotProgress {
        self.slots.get(slot).cloned().unwrap_or_default()
    }

    fn slot_mut(&mut self, slot: &str) -> &mut SlotProgress {
        self.slots.entry(slot.to_owned()).or_default()
    }

    /// Whether every slot of the run has ended, with a choice or without one.
    pub fn all_settled(&self) -> bool {
        self.slot_order
            .iter()
            .all(|slot| self.slots.get(slot).is_some_and(|it| it.outcome.is_some()))
    }

    /// Applies one event. The only place the progress of a run changes.
    // One arm per event, in the order the journal's vocabulary lists them: splitting the match
    // would hide that the list is closed.
    #[allow(clippy::too_many_lines)]
    pub fn apply_event(&mut self, event: &Event) {
        match event {
            Event::ReleaseRecorded { kb_release } => self.kb_release = Some(*kb_release),
            Event::BrainChecked => self.brain_checked = true,
            Event::BrainReplaced { cause } => self.brain_replaced = Some(cause.clone()),
            Event::ProfileRecorded { profile_hash, .. } => {
                self.profile_hash = Some(profile_hash.clone());
            }
            Event::InputsChanged {
                profile_hash,
                kb_release,
            } => {
                self.profile_hash = Some(profile_hash.clone());
                self.kb_release = Some(*kb_release);
                // What was chosen was chosen among candidates that may no longer be the ranking.
                self.slots.clear();
                self.notes.clear();
                self.pending = None;
                self.plan_written = false;
                self.review_written = false;
                self.refused_pick = None;
            }
            Event::IntentRecorded { intent, slots } => {
                self.intent = Some(*intent);
                self.slot_order.clone_from(slots);
            }
            Event::AskedAgain { slot, cause, field } => {
                let held = self.slot_mut(slot);
                held.rung = Rung::AskAgain;
                held.outcome = None;
                held.refusal = Some(Refusal {
                    cause: cause.clone(),
                    field: field.clone(),
                });
            }
            Event::FellToDefault { slot, .. } => {
                let held = self.slot_mut(slot);
                held.rung = Rung::Default;
                held.outcome = None;
                held.refusal = None;
            }
            Event::HandedToUser { slot } => {
                let held = self.slot_mut(slot);
                held.rung = Rung::User;
                held.outcome = None;
            }
            Event::SlotDecided {
                slot,
                candidate,
                by,
                rung,
                why,
            } => {
                self.slot_mut(slot).outcome = Some(SlotOutcome::Chosen {
                    candidate: candidate.clone(),
                    by: *by,
                    rung: *rung,
                    why: why.clone(),
                });
                // A plan on disk was written for the choices as they stood before this one.
                self.plan_written = false;
                self.review_written = false;
            }
            Event::SlotUndecided {
                slot,
                cause,
                reason,
            } => {
                self.slot_mut(slot).outcome = Some(SlotOutcome::Undecided {
                    cause: cause.clone(),
                    reason: reason.clone(),
                });
            }
            Event::Abstained { slot, reason } => {
                self.slot_mut(slot).abstained = Some(reason.clone());
            }
            Event::SamplesDisagreed {
                slot,
                first,
                second,
            } => {
                self.slot_mut(slot).disagreement = Some((first.clone(), second.clone()));
            }
            Event::QuestionAsked { slot, card } => {
                let held = self.slot_mut(slot);
                if matches!(card, Card::Pick { .. }) {
                    held.pick_asked = true;
                } else {
                    held.questions += 1;
                }
                self.pending = Some((slot.clone(), card.clone()));
            }
            Event::QuestionAnswered { slot, option } => {
                if let Some((_, card)) = self.pending.take() {
                    let held = self.slot_mut(slot);
                    if matches!(card, Card::Pick { .. }) {
                        held.user_pick = Some(option.clone());
                    } else {
                        held.last_result = Some(answer_as_data(&card, option));
                    }
                }
            }
            Event::QuestionUnanswered { slot } => {
                if let Some((_, card)) = self.pending.take() {
                    let held = self.slot_mut(slot);
                    if !matches!(card, Card::Pick { .. }) {
                        held.last_result = Some(unanswered_as_data(&card));
                    }
                    held.unanswered.push(card);
                }
            }
            Event::Searched { slot, query, k, .. } => {
                let held = self.slot_mut(slot);
                held.searches += 1;
                held.search = Some((query.clone(), *k));
            }
            Event::Noted { slot, text } => {
                self.slot_mut(slot).notes += 1;
                self.notes.push(text.clone());
                while self.notes.len() > NOTES_MAX {
                    self.notes.remove(0);
                }
            }
            Event::BrainBudgetSpent => self.budget_spent = true,
            Event::ChoiceRefused {
                slot,
                candidate,
                violation,
            } => {
                let held = self.slot_mut(slot);
                held.outcome = None;
                if !held.was_refused(candidate) {
                    held.refused.push((candidate.clone(), violation.clone()));
                }
            }
            Event::PlanWritten { .. } => {
                self.plan_written = true;
                self.review_written = false;
                self.refused_pick = None;
            }
            Event::ReviewWritten { .. } => {
                self.review_written = true;
            }
            Event::PickRefused {
                slot,
                candidate,
                violation,
            } => {
                self.refused_pick = Some((slot.clone(), candidate.clone(), violation.clone()));
            }
            // Evidence and commentary: they are in the journal for a reader, and nothing about
            // where the run stands depends on them.
            Event::BrainRecorded { .. }
            | Event::BrainPaused { .. }
            | Event::CandidatesRanked { .. }
            | Event::SlotLimitReached { .. }
            | Event::ContextOverBudget { .. }
            | Event::PlanChecked
            | Event::Picked { .. }
            | Event::Resumed
            | Event::Approved { .. }
            | Event::Superseded { .. } => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{Log, MemoryLog, transition_record};
    use crate::question::CardOption;
    use fire_types::RunId;

    fn slot() -> String {
        "text".to_owned()
    }

    #[test]
    fn a_journal_folds_back_to_where_the_run_stood() {
        let mut log = MemoryLog::new();
        let stage = Stage::Plan;
        for event in [
            Event::ReleaseRecorded { kb_release: 7 },
            Event::ProfileRecorded {
                profile_hash: "h1".to_owned(),
                hardware_class: None,
            },
            Event::IntentRecorded {
                intent: Intent::Balanced,
                slots: vec![slot()],
            },
            Event::AskedAgain {
                slot: slot(),
                cause: "unknown_value".to_owned(),
                field: "candidate".to_owned(),
            },
            Event::FellToDefault {
                slot: slot(),
                cause: "brain_invalid_output".to_owned(),
            },
            Event::SlotDecided {
                slot: slot(),
                candidate: "cand.one".to_owned(),
                by: ChosenBy::Default,
                rung: Rung::Default,
                why: "the default".to_owned(),
            },
        ] {
            log.event(stage, &event).unwrap();
        }
        let progress = Progress::fold(log.records()).unwrap();
        assert_eq!(progress.kb_release, Some(7));
        assert_eq!(progress.profile_hash.as_deref(), Some("h1"));
        assert_eq!(progress.intent, Some(Intent::Balanced));
        let held = progress.slot("text");
        assert_eq!(held.rung, Rung::Default);
        assert_eq!(held.chosen(), Some("cand.one"));
        assert!(progress.all_settled());
    }

    #[test]
    fn the_last_move_is_where_the_run_stands_and_a_pause_remembers_where_from() {
        let run_id = RunId::generate();
        let records = [
            transition_record(run_id, Stage::Welcome, Stage::KbSync),
            transition_record(run_id, Stage::KbSync, Stage::BrainSelect),
            transition_record(run_id, Stage::BrainSelect, Stage::BrainCheck),
            transition_record(run_id, Stage::BrainCheck, Stage::PausedBrain),
        ];
        let progress = Progress::fold(&records).unwrap();
        assert_eq!(progress.stage, Stage::PausedBrain);
        assert_eq!(progress.paused_from, Some(Stage::BrainCheck));
    }

    #[test]
    fn changed_inputs_forget_every_choice() {
        let mut progress = Progress::new();
        progress.apply_event(&Event::SlotDecided {
            slot: slot(),
            candidate: "cand.one".to_owned(),
            by: ChosenBy::Brain,
            rung: Rung::Ask,
            why: "it fits".to_owned(),
        });
        progress.apply_event(&Event::Noted {
            slot: slot(),
            text: "a note".to_owned(),
        });
        progress.apply_event(&Event::InputsChanged {
            profile_hash: "h2".to_owned(),
            kb_release: 8,
        });
        assert_eq!(progress.slots.len(), 0);
        assert_eq!(progress.notes.len(), 0);
        assert_eq!(progress.profile_hash.as_deref(), Some("h2"));
        assert_eq!(progress.kb_release, Some(8));
    }

    #[test]
    fn a_refused_choice_is_remembered_and_the_slot_is_open_again() {
        let mut progress = Progress::new();
        progress.apply_event(&Event::SlotDecided {
            slot: slot(),
            candidate: "cand.one".to_owned(),
            by: ChosenBy::Brain,
            rung: Rung::Ask,
            why: "it fits".to_owned(),
        });
        progress.apply_event(&Event::ChoiceRefused {
            slot: slot(),
            candidate: "cand.one".to_owned(),
            violation: "disk_space".to_owned(),
        });
        let held = progress.slot("text");
        assert_eq!(held.outcome, None);
        assert!(held.was_refused("cand.one"));
        assert!(!held.was_refused("cand.two"));
    }

    #[test]
    fn an_answer_becomes_the_next_calls_last_result_and_a_question_is_counted_once() {
        let card = Card::Prepared {
            id: "question.example".to_owned(),
            text: "Which?".to_owned(),
            options: vec![CardOption {
                id: "yes".to_owned(),
                label: "Yes".to_owned(),
            }],
        };
        let mut progress = Progress::new();
        progress.apply_event(&Event::QuestionAsked {
            slot: slot(),
            card: card.clone(),
        });
        assert_eq!(progress.pending, Some((slot(), card)));
        assert_eq!(progress.slot("text").questions, 1);

        progress.apply_event(&Event::QuestionAnswered {
            slot: slot(),
            option: "yes".to_owned(),
        });
        assert_eq!(progress.pending, None);
        assert_eq!(
            progress.slot("text").last_result.as_deref(),
            Some("question: question.example\nanswer: yes\nanswer_label: Yes")
        );
        assert_eq!(progress.slot("text").questions, 1);
    }

    #[test]
    fn at_most_ten_notes_are_kept_and_the_oldest_goes_first() {
        let mut progress = Progress::new();
        for n in 0..14 {
            progress.apply_event(&Event::Noted {
                slot: slot(),
                text: format!("note {n}"),
            });
        }
        assert_eq!(progress.notes.len(), NOTES_MAX);
        assert_eq!(progress.notes[0], "note 4");
        assert_eq!(progress.slot("text").notes, 14);
    }

    #[test]
    fn a_record_this_build_does_not_know_is_refused() {
        let run_id = RunId::generate();
        let mut note = JournalRecord::new(run_id, Stage::Plan.run_state(), JournalKind::Note);
        note.outputs
            .insert("code".to_owned(), serde_json::json!("ran_a_step"));
        assert_eq!(
            Progress::fold(&[note]).unwrap_err().code(),
            "unsupported_journal"
        );

        let step = JournalRecord::new(run_id, fire_types::RunState::Execute, JournalKind::Step);
        assert_eq!(
            Progress::fold(&[step]).unwrap_err().code(),
            "unsupported_journal"
        );
    }
}
