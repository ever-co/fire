// SPDX-License-Identifier: Apache-2.0
//! Why the hard-constraint check refused a choice (spec F09, D-F09-16).
//!
//! A violation is a code, the slot and candidate it is about, and one sentence. The code is what
//! the journal keeps and what the brain is told on its second attempt; the sentence is for the
//! person reading the review.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Which hard constraint a choice broke.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViolationCode {
    /// The candidate does not fit in memory with its cache and headroom.
    DoesNotFit,
    /// The choices that stay loaded together do not fit together.
    Residency,
    /// The downloads do not fit on the volume that holds the models.
    DiskSpace,
    /// The licence is not one the user's constraints allow.
    Licence,
    /// A constraint the user set does not hold.
    Constraint,
    /// A precondition of one of the recipes does not hold on this machine.
    Precondition,
    /// One of the recipes conflicts with something on this machine.
    Conflict,
    /// A recipe the choice needs is not offered whole on this machine: it has no variant for
    /// it, two that are equal, a parameter with no value, a step this build does not carry
    /// out. The detail begins with the action's code as F04 spells it.
    Recipe,
    /// The ranking filtered the candidate out before any check here.
    Rejected,
    /// A model nobody has run, chosen by anything but a person: a brain, the knowledge base's
    /// default, a re-plan. Only a person's naming or pick chooses one (spec F09, D-F09-142).
    CandidateNotAskedFor,
}

impl ViolationCode {
    /// The code as the journal writes it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DoesNotFit => "does_not_fit",
            Self::Residency => "residency",
            Self::DiskSpace => "disk_space",
            Self::Licence => "licence",
            Self::Constraint => "constraint",
            Self::Precondition => "precondition",
            Self::Conflict => "conflict",
            Self::Recipe => "recipe_refused",
            Self::Rejected => "rejected",
            Self::CandidateNotAskedFor => "candidate_not_asked_for",
        }
    }
}

impl fmt::Display for ViolationCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One refusal of the hard-constraint check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Violation {
    /// Which constraint.
    pub code: ViolationCode,
    /// The slot the refused choice was for.
    pub slot: String,
    /// The candidate that was refused.
    pub candidate: String,
    /// One sentence for the person reading the review, built from the numbers that were compared.
    pub detail: String,
}

impl Violation {
    /// A refusal of `candidate` for `slot`.
    pub fn new(
        code: ViolationCode,
        slot: impl Into<String>,
        candidate: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            code,
            slot: slot.into(),
            candidate: candidate.into(),
            detail: detail.into(),
        }
    }
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} for {}: {} ({})",
            self.candidate, self.slot, self.detail, self.code
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_codes_are_written_as_the_spec_names_them() {
        for (code, written) in [
            (ViolationCode::DoesNotFit, "does_not_fit"),
            (ViolationCode::Residency, "residency"),
            (ViolationCode::DiskSpace, "disk_space"),
            (ViolationCode::Licence, "licence"),
            (ViolationCode::Constraint, "constraint"),
            (ViolationCode::Precondition, "precondition"),
            (ViolationCode::Conflict, "conflict"),
            (ViolationCode::Rejected, "rejected"),
        ] {
            assert_eq!(code.as_str(), written);
            assert_eq!(serde_json::to_value(code).unwrap(), written);
        }
    }
}
