// SPDX-License-Identifier: Apache-2.0
//! Where a run stands, and which stage may follow which (spec F09, D-F09-2 and D-F09-3).
//!
//! [`Stage`] is this crate's own type and deliberately smaller than F01's [`RunState`]: it has no
//! member after `REVIEW`. The transition function returns a `Stage`, so in this milestone it
//! cannot return a state in which something is installed, measured or published — not because a
//! check forbids it, but because the type has no such value.

use std::fmt;

use fire_types::{RunState, RunStatus};

/// The stages of a run in this milestone: ten in order, and three beside them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// The run exists. Nothing is shown by this crate.
    Welcome,
    /// The release the run reads is recorded. Nothing is fetched.
    KbSync,
    /// The brain chosen in the settings is recorded.
    BrainSelect,
    /// One constrained check call that must validate.
    BrainCheck,
    /// The machine profile handed in is recorded. Nothing is probed.
    Probe,
    /// The ranked candidates per slot are asked for.
    Filter,
    /// The intent, the slots and the constraints are recorded.
    Intent,
    /// One decision per slot.
    Plan,
    /// The hard constraints over the whole plan.
    Validate,
    /// The plan is written, unapproved. The run stops here.
    Review,
    /// The brain is rate-limited or unreachable, and somebody is there to wait for it.
    PausedBrain,
    /// The run cannot continue.
    Failed,
    /// The run was cancelled.
    Cancelled,
}

impl Stage {
    /// Every stage, the ten in their order and then the three beside them.
    pub const ALL: [Self; 13] = [
        Self::Welcome,
        Self::KbSync,
        Self::BrainSelect,
        Self::BrainCheck,
        Self::Probe,
        Self::Filter,
        Self::Intent,
        Self::Plan,
        Self::Validate,
        Self::Review,
        Self::PausedBrain,
        Self::Failed,
        Self::Cancelled,
    ];

    /// The stage as F01's run files write it.
    pub const fn run_state(self) -> RunState {
        match self {
            Self::Welcome => RunState::Welcome,
            Self::KbSync => RunState::KbSync,
            Self::BrainSelect => RunState::BrainSelect,
            Self::BrainCheck => RunState::BrainCheck,
            Self::Probe => RunState::Probe,
            Self::Filter => RunState::Filter,
            Self::Intent => RunState::Intent,
            Self::Plan => RunState::Plan,
            Self::Validate => RunState::Validate,
            Self::Review => RunState::Review,
            Self::PausedBrain => RunState::PausedBrain,
            Self::Failed => RunState::Failed,
            Self::Cancelled => RunState::Cancelled,
        }
    }

    /// The stage a run file's state names, when this build has one for it.
    ///
    /// `None` for every state after `REVIEW` and for the side states that belong to execution: a
    /// run that stands there was written by a build that can do more than this one, and reading
    /// it as something else would be a guess.
    pub const fn from_run_state(state: RunState) -> Option<Self> {
        match state {
            RunState::Welcome => Some(Self::Welcome),
            RunState::KbSync => Some(Self::KbSync),
            RunState::BrainSelect => Some(Self::BrainSelect),
            RunState::BrainCheck => Some(Self::BrainCheck),
            RunState::Probe => Some(Self::Probe),
            RunState::Filter => Some(Self::Filter),
            RunState::Intent => Some(Self::Intent),
            RunState::Plan => Some(Self::Plan),
            RunState::Validate => Some(Self::Validate),
            RunState::Review => Some(Self::Review),
            RunState::PausedBrain => Some(Self::PausedBrain),
            RunState::Failed => Some(Self::Failed),
            RunState::Cancelled => Some(Self::Cancelled),
            RunState::Execute
            | RunState::Bench
            | RunState::Tune
            | RunState::Verify
            | RunState::Publish
            | RunState::Done
            | RunState::WaitingApproval
            | RunState::WaitingReboot
            | RunState::RollingBack => None,
        }
    }

    /// The status the local API shows for a run in this stage.
    ///
    /// A run in `REVIEW` is still in progress: a plan nobody approved is not an outcome
    /// (D-F09-17).
    pub const fn status(self) -> RunStatus {
        match self {
            Self::Welcome => RunStatus::NotStarted,
            Self::PausedBrain => RunStatus::Paused,
            Self::Failed => RunStatus::Failed,
            Self::Cancelled => RunStatus::Cancelled,
            _ => RunStatus::InProgress,
        }
    }

    /// Whether nothing may follow this stage.
    pub const fn is_final(self) -> bool {
        matches!(self, Self::Failed | Self::Cancelled)
    }

    /// Whether a run may move from this stage to `next`. The closed table of D-F09-3.
    pub const fn may_move_to(self, next: Self) -> bool {
        if self.is_final() {
            return false;
        }
        // Any stage that is not final may fail or be cancelled.
        if matches!(next, Self::Failed | Self::Cancelled) {
            return true;
        }
        match self {
            // The ten stages, in order; a changed intent is ranked again; a refused choice goes
            // back to be chosen again and an edit goes back to be checked; the two stages that
            // ask a brain may wait for it and come back. Every stage after the probe may return
            // to it, for a machine or a release that changed under the run (D-F09-23).
            Self::Welcome => matches!(next, Self::KbSync),
            Self::KbSync => matches!(next, Self::BrainSelect),
            Self::BrainSelect => matches!(next, Self::BrainCheck),
            Self::BrainCheck => matches!(next, Self::Probe | Self::PausedBrain),
            Self::Probe => matches!(next, Self::Filter),
            Self::Filter => matches!(next, Self::Intent | Self::Probe),
            Self::Intent => matches!(next, Self::Plan | Self::Filter | Self::Probe),
            Self::Plan => matches!(next, Self::Validate | Self::PausedBrain | Self::Probe),
            Self::Validate => matches!(next, Self::Review | Self::Plan | Self::Probe),
            Self::Review => matches!(next, Self::Validate | Self::Probe),
            Self::PausedBrain => matches!(next, Self::BrainCheck | Self::Plan | Self::Probe),
            Self::Failed | Self::Cancelled => false,
        }
    }

    /// The name as the run files write it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Welcome => "WELCOME",
            Self::KbSync => "KB_SYNC",
            Self::BrainSelect => "BRAIN_SELECT",
            Self::BrainCheck => "BRAIN_CHECK",
            Self::Probe => "PROBE",
            Self::Filter => "FILTER",
            Self::Intent => "INTENT",
            Self::Plan => "PLAN",
            Self::Validate => "VALIDATE",
            Self::Review => "REVIEW",
            Self::PausedBrain => "PAUSED_BRAIN",
            Self::Failed => "FAILED",
            Self::Cancelled => "CANCELLED",
        }
    }
}

impl fmt::Display for Stage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table of D-F09-3, written out a second time and by hand, so that a change to
    /// `may_move_to` has to be made twice to pass.
    fn allowed(from: Stage, to: Stage) -> bool {
        use Stage::{
            BrainCheck, BrainSelect, Cancelled, Failed, Filter, Intent, KbSync, PausedBrain, Plan,
            Probe, Review, Validate, Welcome,
        };
        let moves: &[(Stage, &[Stage])] = &[
            (Welcome, &[KbSync, Failed, Cancelled]),
            (KbSync, &[BrainSelect, Failed, Cancelled]),
            (BrainSelect, &[BrainCheck, Failed, Cancelled]),
            (BrainCheck, &[Probe, PausedBrain, Failed, Cancelled]),
            (Probe, &[Filter, Failed, Cancelled]),
            (Filter, &[Intent, Probe, Failed, Cancelled]),
            (Intent, &[Plan, Filter, Probe, Failed, Cancelled]),
            (Plan, &[Validate, PausedBrain, Probe, Failed, Cancelled]),
            (Validate, &[Review, Plan, Probe, Failed, Cancelled]),
            (Review, &[Validate, Probe, Failed, Cancelled]),
            (PausedBrain, &[BrainCheck, Plan, Probe, Failed, Cancelled]),
            (Failed, &[]),
            (Cancelled, &[]),
        ];
        moves
            .iter()
            .find(|(stage, _)| *stage == from)
            .is_some_and(|(_, next)| next.contains(&to))
    }

    #[test]
    fn the_moves_are_the_closed_table() {
        for from in Stage::ALL {
            for to in Stage::ALL {
                assert_eq!(
                    from.may_move_to(to),
                    allowed(from, to),
                    "{from} -> {to} disagrees with the table"
                );
            }
        }
    }

    #[test]
    fn nothing_follows_a_final_stage() {
        for last in [Stage::Failed, Stage::Cancelled] {
            assert!(last.is_final());
            assert!(Stage::ALL.into_iter().all(|next| !last.may_move_to(next)));
        }
    }

    #[test]
    fn every_stage_round_trips_through_the_run_files_state() {
        for stage in Stage::ALL {
            assert_eq!(Stage::from_run_state(stage.run_state()), Some(stage));
            let written = serde_json::to_value(stage.run_state()).unwrap();
            assert_eq!(written.as_str(), Some(stage.as_str()));
        }
    }

    #[test]
    fn no_stage_exists_for_a_state_this_milestone_does_not_have() {
        for later in [
            RunState::Execute,
            RunState::Bench,
            RunState::Tune,
            RunState::Verify,
            RunState::Publish,
            RunState::Done,
            RunState::WaitingApproval,
            RunState::WaitingReboot,
            RunState::RollingBack,
        ] {
            assert_eq!(Stage::from_run_state(later), None, "{later:?}");
            assert!(
                Stage::ALL
                    .into_iter()
                    .all(|stage| stage.run_state() != later),
                "{later:?} is reachable"
            );
        }
    }

    #[test]
    fn a_run_in_review_is_not_finished() {
        assert_eq!(Stage::Review.status(), RunStatus::InProgress);
        assert_eq!(Stage::Welcome.status(), RunStatus::NotStarted);
        assert_eq!(Stage::PausedBrain.status(), RunStatus::Paused);
        assert_eq!(Stage::Failed.status(), RunStatus::Failed);
        assert_eq!(Stage::Cancelled.status(), RunStatus::Cancelled);
    }
}
