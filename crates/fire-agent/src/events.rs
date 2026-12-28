// SPDX-License-Identifier: Apache-2.0
//! The events of a run, for a view (spec F09, D-F09-38).
//!
//! The journal is the run's memory, and it holds more than a view may be shown: what was
//! searched for, what a model noted, the words of a question. An event is the public reading of
//! one journal line, and [`of_record`] is the one place that reading is defined. A run publishes
//! through it as it appends, and a reader in another process — the server, which takes no lock —
//! applies the same function to the lines it reads from `journal.jsonl`, so the two can never
//! tell different stories about one run.

use fire_types::recipe::RebootUntil;
use fire_types::{
    ELEVATION_REQUESTED, JournalKind, JournalRecord, RestartBy, ResumeHook, RunEvent, RunEventKind,
    ServiceId, ServiceState, StepResult,
};

use crate::event::Event;
use crate::question::Card;

/// Where a run's events go while it advances.
///
/// Publishing cannot fail and cannot stop a run: a view that is not listening is not the run's
/// concern, and the journal already holds everything an event says.
pub trait Publish {
    /// Takes one event. Called after the journal line it reads is on disk.
    fn publish(&mut self, event: &RunEvent);
}

/// The event a journal line stands for, when it stands for one.
///
/// A line that is a brain call, a search, a note or anything else a view has no need of gives
/// none. No text a brain wrote and no text sent to a brain is ever copied: a question gives its
/// prepared id or nothing, and a refusal gives the code of the check that refused it.
pub fn of_record(record: &JournalRecord) -> Option<RunEvent> {
    let what = match record.kind {
        JournalKind::Transition => {
            let moved = record.transition.as_ref()?;
            RunEventKind::StateEntered {
                from: moved.from,
                state: moved.to,
            }
        }
        // The executor's note before the helper asks for an administrator (D-F09-111).
        JournalKind::Note
            if record
                .outputs
                .get("code")
                .and_then(serde_json::Value::as_str)
                == Some(ELEVATION_REQUESTED) =>
        {
            RunEventKind::ElevationRequested {
                n: action_of(record)?,
                prompt: word(record.outputs.get("prompt")?)?,
            }
        }
        JournalKind::Note => match Event::from_outputs(&record.outputs).ok()? {
            Event::QuestionAsked { slot, card } => RunEventKind::QuestionAsked {
                slot,
                question: match card {
                    Card::Prepared { id, .. } => Some(id),
                    Card::Free { .. } | Card::Pick { .. } => None,
                },
            },
            Event::SlotDecided {
                slot,
                candidate,
                by,
                ..
            } => RunEventKind::CandidateChosen {
                slot,
                candidate,
                by,
            },
            Event::ChoiceRefused {
                slot,
                candidate,
                violation,
            }
            | Event::PickRefused {
                slot,
                candidate,
                violation,
            } => RunEventKind::ChoiceRefused {
                slot,
                candidate,
                code: violation,
            },
            Event::SlotUndecided { slot, cause, .. } => RunEventKind::SlotUndecided { slot, cause },
            Event::ReviewWritten {
                plan_revision,
                complete,
            } => RunEventKind::ReviewReady {
                plan_revision,
                complete,
            },
            Event::Approved { max_class, consent } => RunEventKind::Approved { max_class, consent },
            _ => return None,
        },
        // The lines of execution (D-F09-57). Each says which action of the plan's list it is
        // about; a line that does not — the run's own effect at `PUBLISH` — is no event.
        JournalKind::Step => {
            let step = record.step.as_ref()?;
            RunEventKind::StepStarted {
                n: action_of(record)?,
                recipe: step.recipe.clone(),
                step: step.id.clone(),
                kind: step.kind,
            }
        }
        JournalKind::Result => of_result(record)?,
        JournalKind::Undo => RunEventKind::UndoApplied {
            undo_ref: record.undo_ref?,
            kept: record.is_kept_undo(),
        },
        JournalKind::Brain => return None,
    };
    Some(RunEvent {
        run_id: record.run_id,
        seq: record.seq,
        at: record.at,
        what,
    })
}

/// The event an action's `result` line stands for: the instance's state for a service action
/// that ended well, the wait for an action that wrote one (D-F09-111), and otherwise the end.
fn of_result(record: &JournalRecord) -> Option<RunEventKind> {
    let n = action_of(record)?;
    let result = record.result?;
    let said = |name: &str| record.outputs.get(name).and_then(serde_json::Value::as_str);
    // An action that wrote the wait for a restart is read as the wait, in the place of its end.
    if result == StepResult::Ok
        && record.outputs.get("waiting") == Some(&serde_json::Value::Bool(true))
        && let (Some(hook), Some(until)) = (
            record.outputs.get("hook").and_then(word::<ResumeHook>),
            record.outputs.get("until").and_then(word::<RebootUntil>),
        )
    {
        let restart_by = record.outputs.get("restart_by").and_then(word::<RestartBy>);
        return Some(RunEventKind::WaitingReboot {
            n,
            hook,
            until,
            restart_by,
        });
    }
    let state = match (result, said("op")) {
        (StepResult::Ok, Some("register")) => Some(ServiceState::Registered),
        (StepResult::Ok, Some("start" | "restart")) => Some(ServiceState::Ready),
        (StepResult::Ok, Some("stop")) => Some(ServiceState::Stopped),
        _ => None,
    };
    let service = said("service_id").and_then(|id| id.parse::<ServiceId>().ok());
    Some(match (state, service) {
        (Some(state), Some(service)) => RunEventKind::ServiceState { n, service, state },
        _ => RunEventKind::StepFinished {
            n,
            result,
            code: said("code").map(str::to_owned),
        },
    })
}

/// A word of a closed vocabulary, as a line writes it.
fn word<T: serde::de::DeserializeOwned>(value: &serde_json::Value) -> Option<T> {
    serde_json::from_value(value.clone()).ok()
}

/// Which action of the plan's list a line of execution is about.
fn action_of(record: &JournalRecord) -> Option<u32> {
    record
        .outputs
        .get("action")
        .and_then(serde_json::Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
}

/// The events of a journal, in order: what a view that joined late is shown first.
pub fn of_journal(records: &[JournalRecord]) -> Vec<RunEvent> {
    records.iter().filter_map(of_record).collect()
}

/// How often one action's `progress` is published at most: four times a second (D-F09-57).
pub const PACE: std::time::Duration = std::time::Duration::from_millis(250);

/// The `progress` events of a run, as the executor counts a download's bytes (spec F09,
/// D-F09-112).
///
/// It reads no journal line, so it is published here, by the process that carries the run, and
/// nowhere else: at most once per [`PACE`] for each action, and always when the download is
/// whole. Each carries the `seq` of the last line the run wrote — its action's `step` line —
/// which whoever observes the journal keeps in `seq`.
pub struct Paced<'a> {
    run_id: fire_types::RunId,
    seq: &'a std::cell::Cell<u64>,
    publish: &'a mut dyn Publish,
    clock: Box<dyn FnMut() -> std::time::Duration + 'a>,
    last: std::collections::BTreeMap<u32, std::time::Duration>,
    whole: std::collections::BTreeSet<u32>,
}

impl<'a> Paced<'a> {
    /// Publishes the progress of `run_id` to `publish`, timed by the monotonic clock.
    pub fn new(
        run_id: fire_types::RunId,
        seq: &'a std::cell::Cell<u64>,
        publish: &'a mut dyn Publish,
    ) -> Self {
        let start = std::time::Instant::now();
        Self::timed(run_id, seq, publish, Box::new(move || start.elapsed()))
    }

    /// The same, timed by `clock`: how long since a fixed moment. A test hands it a clock it
    /// moves itself.
    pub fn timed(
        run_id: fire_types::RunId,
        seq: &'a std::cell::Cell<u64>,
        publish: &'a mut dyn Publish,
        clock: Box<dyn FnMut() -> std::time::Duration + 'a>,
    ) -> Self {
        Self {
            run_id,
            seq,
            publish,
            clock,
            last: std::collections::BTreeMap::new(),
            whole: std::collections::BTreeSet::new(),
        }
    }
}

impl fire_recipe::Progress for Paced<'_> {
    fn bytes(&mut self, n: u32, done: u64, total: u64) {
        let now = (self.clock)();
        let whole = total > 0 && done >= total;
        if whole && !self.whole.insert(n) {
            return;
        }
        let due = self
            .last
            .get(&n)
            .is_none_or(|at| now.saturating_sub(*at) >= PACE);
        if !(due || whole) {
            return;
        }
        self.last.insert(n, now);
        self.publish.publish(&RunEvent {
            run_id: self.run_id,
            seq: self.seq.get(),
            at: fire_types::Timestamp::now(),
            what: RunEventKind::Progress { n, done, total },
        });
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use fire_types::kb::ConsentFlag;
    use fire_types::{ChosenBy, ElevationPrompt, RunId, RunState, SafetyClass};
    use serde_json::json;

    use super::*;
    use crate::event::Rung;
    use crate::files::{event_record, transition_record};
    use crate::question::CardOption;
    use crate::stage::Stage;

    fn line(seq: u64, mut record: JournalRecord) -> JournalRecord {
        record.seq = seq;
        record
    }

    #[test]
    fn a_move_a_choice_a_refusal_and_the_review_are_events() {
        let run_id = RunId::generate();
        let records = vec![
            line(1, transition_record(run_id, Stage::Plan, Stage::Validate)),
            line(
                2,
                event_record(
                    run_id,
                    Stage::Plan,
                    &Event::SlotDecided {
                        slot: "text".to_owned(),
                        candidate: "engine.a/file.b".to_owned(),
                        by: ChosenBy::Default,
                        rung: Rung::Default,
                        why: "the default".to_owned(),
                    },
                ),
            ),
            line(
                3,
                event_record(
                    run_id,
                    Stage::Validate,
                    &Event::ChoiceRefused {
                        slot: "text".to_owned(),
                        candidate: "engine.a/file.c".to_owned(),
                        violation: "DISK_SPACE".to_owned(),
                    },
                ),
            ),
            line(
                4,
                event_record(
                    run_id,
                    Stage::Review,
                    &Event::ReviewWritten {
                        plan_revision: 1,
                        complete: true,
                    },
                ),
            ),
        ];
        let events = of_journal(&records);
        let names: Vec<&str> = events.iter().map(|event| event.what.name()).collect();
        assert_eq!(
            names,
            [
                "state_entered",
                "candidate_chosen",
                "choice_refused",
                "review_ready"
            ]
        );
        assert_eq!(
            events.iter().map(|event| event.seq).collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );
        assert!(events.iter().all(|event| event.run_id == run_id));
    }

    /// Spec F09, D-F09-111 (F12's `AR-F09-25`): the prompt the launcher announced, the wait an
    /// action wrote, and the approval are each the reading of one line.
    #[test]
    fn the_prompt_the_wait_and_the_approval_are_each_the_reading_of_one_line() {
        let run_id = RunId::generate();
        let at = |state, kind, outputs: serde_json::Value, result| {
            let mut record = JournalRecord::new(run_id, state, kind);
            record.outputs = outputs.as_object().unwrap().clone();
            record.result = result;
            record
        };
        let records = vec![
            line(
                1,
                event_record(
                    run_id,
                    Stage::Review,
                    &Event::Approved {
                        max_class: SafetyClass::S4,
                        consent: vec![ConsentFlag::Licence],
                    },
                ),
            ),
            line(
                2,
                at(
                    RunState::Execute,
                    JournalKind::Note,
                    json!({ "code": ELEVATION_REQUESTED, "action": 2, "prompt": "terminal" }),
                    None,
                ),
            ),
            line(
                3,
                at(
                    RunState::Execute,
                    JournalKind::Result,
                    json!({
                        "action": 3, "waiting": true, "boot": "boot-1", "until": "sign_in",
                        "hook": "none", "hook_ref": 4
                    }),
                    Some(StepResult::Ok),
                ),
            ),
            // A prompt that is no word of the vocabulary, and a wait that failed, are not
            // read as what they are not.
            line(
                4,
                at(
                    RunState::Execute,
                    JournalKind::Note,
                    json!({ "code": ELEVATION_REQUESTED, "action": 5, "prompt": "dialog" }),
                    None,
                ),
            ),
            line(
                5,
                at(
                    RunState::Execute,
                    JournalKind::Result,
                    json!({ "action": 6, "waiting": true, "hook": "set", "until": "boot" }),
                    Some(StepResult::Failed),
                ),
            ),
        ];
        let events = of_journal(&records);
        let what: Vec<RunEventKind> = events.iter().map(|event| event.what.clone()).collect();
        assert_eq!(
            what,
            [
                RunEventKind::Approved {
                    max_class: SafetyClass::S4,
                    consent: vec![ConsentFlag::Licence],
                },
                RunEventKind::ElevationRequested {
                    n: 2,
                    prompt: ElevationPrompt::Terminal,
                },
                RunEventKind::WaitingReboot {
                    n: 3,
                    hook: ResumeHook::NotSet,
                    until: RebootUntil::SignIn,
                    restart_by: None,
                },
                RunEventKind::StepFinished {
                    n: 6,
                    result: StepResult::Failed,
                    code: None,
                },
            ]
        );
        assert_eq!(
            events.iter().map(|event| event.seq).collect::<Vec<_>>(),
            [1, 2, 3, 5]
        );
        let written = serde_json::to_value(&events[2]).unwrap();
        assert_eq!(
            written,
            json!({
                "run_id": run_id.to_string(), "seq": 3, "at": events[2].at,
                "type": "waiting_reboot", "n": 3, "hook": "none", "until": "sign_in"
            })
        );
    }

    /// Spec F09, D-F09-112 (A-F09-67): `progress` at most once per pace for each action, always
    /// when the download is whole and only once then, with the `seq` the journal is at.
    #[test]
    fn progress_is_paced_for_each_action_and_said_when_whole() {
        use fire_recipe::Progress as _;

        struct Heard(Vec<RunEvent>);
        impl Publish for Heard {
            fn publish(&mut self, event: &RunEvent) {
                self.0.push(event.clone());
            }
        }
        let run_id = RunId::generate();
        let seq = std::cell::Cell::new(7);
        let mut heard = Heard(Vec::new());
        let now = std::rc::Rc::new(std::cell::Cell::new(0_u64));
        let tick = now.clone();
        {
            let mut paced = Paced::timed(
                run_id,
                &seq,
                &mut heard,
                Box::new(move || std::time::Duration::from_millis(tick.get())),
            );
            paced.bytes(1, 0, 100);
            now.set(100);
            paced.bytes(1, 10, 100); // too soon
            paced.bytes(2, 5, 50); // another action
            now.set(250);
            paced.bytes(1, 20, 100);
            seq.set(9);
            now.set(260);
            paced.bytes(1, 100, 100); // whole, though soon
            now.set(900);
            paced.bytes(1, 100, 100); // whole again
        }
        let said: Vec<(u64, RunEventKind)> = heard
            .0
            .iter()
            .map(|event| (event.seq, event.what.clone()))
            .collect();
        let progress = |n, done, total| RunEventKind::Progress { n, done, total };
        assert_eq!(
            said,
            [
                (7, progress(1, 0, 100)),
                (7, progress(2, 5, 50)),
                (7, progress(1, 20, 100)),
                (9, progress(1, 100, 100)),
            ]
        );
        assert!(heard.0.iter().all(|event| event.run_id == run_id));
    }

    /// The rule that matters most here: nothing a brain wrote, and nothing written for a brain,
    /// leaves through an event.
    #[test]
    fn no_event_carries_the_words_of_a_question_a_search_or_a_note() {
        let run_id = RunId::generate();
        let secret = "WORDS-THAT-MUST-NOT-LEAVE";
        let records = vec![
            line(
                1,
                event_record(
                    run_id,
                    Stage::Plan,
                    &Event::QuestionAsked {
                        slot: "text".to_owned(),
                        card: Card::Free {
                            text: secret.to_owned(),
                            options: vec![secret.to_owned()],
                        },
                    },
                ),
            ),
            line(
                2,
                event_record(
                    run_id,
                    Stage::Plan,
                    &Event::QuestionAsked {
                        slot: "text".to_owned(),
                        card: Card::Prepared {
                            id: "question.prepared".to_owned(),
                            text: secret.to_owned(),
                            options: Vec::<CardOption>::new(),
                        },
                    },
                ),
            ),
            line(
                3,
                event_record(
                    run_id,
                    Stage::Plan,
                    &Event::Searched {
                        slot: "text".to_owned(),
                        query: secret.to_owned(),
                        k: 3,
                        found: 1,
                    },
                ),
            ),
            line(
                4,
                event_record(
                    run_id,
                    Stage::Plan,
                    &Event::Noted {
                        slot: "text".to_owned(),
                        text: secret.to_owned(),
                    },
                ),
            ),
            line(
                5,
                event_record(
                    run_id,
                    Stage::Plan,
                    &Event::SlotDecided {
                        slot: "text".to_owned(),
                        candidate: "engine.a/file.b".to_owned(),
                        by: ChosenBy::Brain,
                        rung: Rung::Ask,
                        why: secret.to_owned(),
                    },
                ),
            ),
        ];
        let events = of_journal(&records);
        // The two questions and the choice; the search and the note are nobody's business.
        assert_eq!(events.len(), 3);
        assert_eq!(
            events[1].what,
            RunEventKind::QuestionAsked {
                slot: "text".to_owned(),
                question: Some("question.prepared".to_owned()),
            }
        );
        let written = serde_json::to_string(&events).unwrap();
        assert!(!written.contains(secret), "{written}");
    }
}
