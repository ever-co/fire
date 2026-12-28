// SPDX-License-Identifier: Apache-2.0
//! How much one run may ask (spec F09, D-F09-15).
//!
//! These numbers bound the mechanism: how often a model is asked, how long it may go without
//! deciding. They say nothing about any engine or model, which is why they are fields here and
//! not entries in the knowledge base (Q-F09-2), exactly as F07's caps on a call are.

/// The limits of one run. The defaults are the architecture's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Brain calls a run may make, the check call and every sample included.
    pub brain_calls: u32,
    /// Candidates one call offers for a slot, best first.
    pub candidates_offered: usize,
    /// Questions a brain may put to the user while deciding one slot.
    pub questions_per_slot: u32,
    /// Searches a brain may run while deciding one slot.
    pub searches_per_slot: u32,
    /// Notes a brain may write while deciding one slot.
    pub notes_per_slot: u32,
    /// Notes a run keeps. The oldest goes when a new one arrives.
    pub notes: usize,
    /// How often the deciding call of a slot is made for a brain that is a model.
    pub samples: u32,
}

impl Limits {
    /// The architecture's limits.
    pub const fn new() -> Self {
        Self {
            brain_calls: 60,
            candidates_offered: 6,
            questions_per_slot: 2,
            searches_per_slot: 2,
            notes_per_slot: 2,
            notes: 10,
            samples: 2,
        }
    }

    /// The same limits with this many brain calls.
    #[must_use]
    pub const fn with_brain_calls(mut self, calls: u32) -> Self {
        self.brain_calls = calls;
        self
    }

    /// The same limits with this many samples of a deciding call.
    #[must_use]
    pub const fn with_samples(mut self, samples: u32) -> Self {
        self.samples = samples;
        self
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_architectures() {
        let limits = Limits::default();
        assert_eq!(limits.brain_calls, 60);
        assert_eq!(limits.candidates_offered, 6);
        assert_eq!(limits.notes, 10);
        assert_eq!(limits.samples, 2);
        assert_eq!(Limits::new().with_brain_calls(3).brain_calls, 3);
        assert_eq!(Limits::new().with_samples(1).samples, 1);
    }
}
