// SPDX-License-Identifier: Apache-2.0
//! Notifications: when Fire needs the person, once, in fixed words (spec F16, D-F16-12, W6).
//!
//! From its own session the shell notifies on a few transitions of the server's words and on
//! nothing else: a plan to review, a question, a restart to make, the system's administrator
//! prompt, a setup that ended. Each notifies once per run — the shell keeps which in memory, so
//! a replay of the same stream notifies nothing more — and not at all while the window is shown
//! and focused, where the page already says it. A notification carries no text from a document:
//! no model's name, no reason. Pressing it shows the window.

use std::collections::BTreeSet;

use fire_types::{ElevationPrompt, RunState};

use crate::documents::{Event, SetupView};
use crate::session::Update;
use crate::words::notification;

/// Works out the notifications from the shell's updates.
#[derive(Debug, Default)]
pub struct Notifier {
    /// The transitions already told or seen, by run (or by what else they are once for).
    told: BTreeSet<(String, &'static str)>,
    /// The setup run the server names, and what it waits for.
    setup: SetupView,
}

impl Notifier {
    /// A notifier that has told nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// Hears one update; returns the sentence to show, if this update is a transition of the table
    /// not told before. `focused`: the window is shown and has focus — the transition is taken as
    /// told, and nothing is shown.
    pub fn hear(&mut self, update: &Update, focused: bool) -> Option<&'static str> {
        let (key, sentence) = match update {
            Update::Status(status) => {
                self.setup_changed(status.setup.clone().unwrap_or_default())?
            }
            Update::Event(Event::Setup(setup)) => self.setup_changed(setup.clone())?,
            Update::Event(Event::Run(run)) => {
                let told = match (run.kind, run.state, run.prompt) {
                    ("elevation_requested", _, Some(ElevationPrompt::System)) => {
                        ("elevation", notification::ELEVATION)
                    }
                    ("state_entered", Some(RunState::Done), _) if self.is_setup(&run.run_id) => {
                        ("done", notification::DONE)
                    }
                    ("state_entered", Some(RunState::Failed), _) if self.is_setup(&run.run_id) => {
                        ("failed", notification::FAILED)
                    }
                    _ => return None,
                };
                ((run.run_id.clone(), told.0), told.1)
            }
            Update::Event(_) => return None,
        };
        if !self.told.insert(key) || focused {
            return None;
        }
        Some(sentence)
    }

    fn is_setup(&self, run: &str) -> bool {
        self.setup.run_id.as_deref() == Some(run)
    }

    /// What `waiting` became, when it became something the table names.
    fn setup_changed(&mut self, now: SetupView) -> Option<((String, &'static str), &'static str)> {
        let before = std::mem::replace(&mut self.setup, now);
        if before.waiting == self.setup.waiting && before.run_id == self.setup.run_id {
            return None;
        }
        let run = self.setup.run_id.clone()?;
        let told = match self.setup.waiting.as_deref()? {
            "approval" => ("approval", notification::APPROVAL),
            "question" | "brain" => ("question", notification::QUESTION),
            "reboot" => ("reboot", notification::REBOOT),
            _ => return None,
        };
        Some(((run, told.0), told.1))
    }
}

/// The system's notifications, as the shell uses them. The program's is the notification
/// plugin; a test's records what it was told.
pub trait Notify {
    /// Shows one sentence. Pressing it shows the window.
    fn show(&self, sentence: &'static str);
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::stream::{Decoder, Frame};

    /// The stream F13 recorded of a whole setup, with an administrator's step and a restart
    /// (`apps/web/fixtures/setup-elevated/events.txt`).
    fn recorded() -> Vec<Update> {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../web/fixtures/setup-elevated/events.txt"
        );
        let bytes = std::fs::read(path).unwrap();
        Decoder::new()
            .feed(&bytes)
            .into_iter()
            .filter_map(|frame| match frame {
                Frame::Event { event, data } => Some(Update::Event(Event::read(&event, &data))),
                Frame::Comment(_) => None,
            })
            .collect()
    }

    fn all(notifier: &mut Notifier, updates: &[Update], focused: bool) -> Vec<&'static str> {
        updates
            .iter()
            .filter_map(|update| notifier.hear(update, focused))
            .collect()
    }

    #[test]
    fn each_transition_notifies_once_with_its_sentence() {
        let mut notifier = Notifier::new();
        let told = all(&mut notifier, &recorded(), false);
        assert_eq!(
            told,
            [
                notification::APPROVAL,
                notification::APPROVAL,
                notification::ELEVATION,
                notification::REBOOT,
                notification::DONE,
            ]
        );
    }

    #[test]
    fn nothing_while_the_window_is_focused() {
        let mut notifier = Notifier::new();
        assert_eq!(all(&mut notifier, &recorded(), true).len(), 0);
        // What was seen while focused is not told later either.
        assert_eq!(all(&mut notifier, &recorded(), false).len(), 0);
    }

    #[test]
    fn a_replay_notifies_nothing_more() {
        let mut notifier = Notifier::new();
        let first = all(&mut notifier, &recorded(), false);
        assert_eq!(first.len(), 5);
        assert_eq!(all(&mut notifier, &recorded(), false).len(), 0);
    }

    #[test]
    fn no_notification_holds_document_text() {
        let every = [
            notification::APPROVAL,
            notification::QUESTION,
            notification::REBOOT,
            notification::ELEVATION,
            notification::DONE,
            notification::FAILED,
            notification::MODEL_STOPPED,
            notification::UPDATE,
        ];
        let documents = String::from_utf8(
            std::fs::read(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../web/fixtures/setup-elevated/events.txt"
            ))
            .unwrap(),
        )
        .unwrap();
        for sentence in every {
            // A fixed sentence: no braces to fill, and none of the stream's words in it.
            assert!(
                !sentence.contains('{')
                    && !sentence.contains("run_")
                    && !sentence.contains("model."),
                "{sentence}"
            );
        }
        // Every sentence the recorded stream made is one of the fixed ones.
        let mut notifier = Notifier::new();
        for told in all(&mut notifier, &recorded(), false) {
            assert!(every.contains(&told));
            assert!(!documents.contains(told));
        }
    }
}
