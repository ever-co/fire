// SPDX-License-Identifier: Apache-2.0
//! The hard constraints over a plan (spec F09, D-F09-16).
//!
//! Checked by code, never by a model: a candidate the ranking kept out stays out; the choices that
//! are loaded together have to fit together; what is downloaded has to fit on the volume that
//! holds the models; the recipes' own conditions have to hold; and what the user ruled out stays
//! ruled out.
//!
//! Every number compared here comes from the ranking, the disk plan or the release's recipes.
//! This module holds no margin and no threshold of its own, and a quantity nobody reported is
//! never treated as zero or as enough: it is left unjudged and the review says so.

use std::collections::BTreeMap;

use fire_types::service::MemoryClaim;
use fire_types::{
    DiskProblemCode, LicenceConstraints, Object, RankedCandidate, ReasonCode, Residency,
    SafetyClass,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::board::Board;
use crate::plan::arrives_and_kept;
use crate::ports::{Knowledge, Planner, Serving};
use crate::residency::{bytes_on, reserved_for};
use crate::violation::{Violation, ViolationCode};

/// What the user ruled out for a run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Constraints {
    /// The most the plan may download, in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_budget_bytes: Option<u64>,
    /// The licence restrictions the user switched on.
    #[serde(default)]
    pub licence: LicenceConstraints,
    /// The highest safety class a step of the plan may have. `S2` is "no change that needs
    /// administrator rights", which is what "no driver changes" comes to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highest_safety: Option<SafetyClass>,
    /// What the model is for: the id of one of the release's workloads (spec F09, D-F09-81).
    /// Absent: the release's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workload: Option<String>,
    /// The device the plan is pinned to, by Fire's stable id, when a person chose one instead
    /// of the class rules' best (spec F09, D-F09-110). Absent: the rules' choice. A run that
    /// is carried on, and an undo that derives a run's list again, plan on the same device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// The model the person named for the text slot (`--model`, `RunRequest.model`): picked
    /// once the run reaches its review, as an edit is (D-F09-18). Kept with the run so that an
    /// attended run that stopped for a question or a brain picks it when it is carried on to
    /// its review (spec F09, D-F09-113). Absent: none was named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The class the run is planned at (`--max-class`, `RunRequest.max_class`) when it is above
    /// S2, kept with the run so that an attended run carried on to its review is planned at the
    /// same grant (spec F09, D-F09-75, D-F09-113). Absent: S2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_class: Option<SafetyClass>,
    /// Whether the person asked to see the models nobody has run that they took (`--untested`,
    /// `RunRequest.untested`; spec F09, D-F09-142). They are then ranked after every curated
    /// one, and chosen by nothing but a person's pick.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub untested: bool,
    /// The models the person named for the slots other than text (`--model <slot>=<name>`,
    /// `RunRequest.models`; spec F09, D-F09-146), by the slot's word: each picked at the review
    /// as the text slot's is. Empty: none was named.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub models: std::collections::BTreeMap<String, String>,
}

impl Constraints {
    /// Which models nobody has run a ranking for this run may judge (D-F09-142): every one
    /// taken when the person asked to see them, else the one they named, else none.
    pub fn untested_ask(&self) -> fire_types::UntestedAsk {
        if self.untested {
            fire_types::UntestedAsk::All
        } else {
            match &self.model {
                Some(model) if fire_types::is_untested_model(model) => {
                    fire_types::UntestedAsk::Named(fire_types::KbRef::from(model.as_str()))
                }
                _ => fire_types::UntestedAsk::None,
            }
        }
    }
    /// The constraints as `run.json` keeps them.
    pub fn to_object(&self) -> Object {
        match serde_json::to_value(self) {
            Ok(Value::Object(object)) => object,
            _ => Object::new(),
        }
    }

    /// Reads them back from `run.json`. A record that holds none gives the defaults.
    pub fn from_object(object: &Object) -> Self {
        serde_json::from_value(Value::Object(object.clone())).unwrap_or_default()
    }
}

/// Which hard constraint a reason of the ranking comes to.
const fn code_of(reason: ReasonCode) -> ViolationCode {
    match reason {
        ReasonCode::DoesNotFit | ReasonCode::NativeContextBelowIntentMinimum => {
            ViolationCode::DoesNotFit
        }
        ReasonCode::LicenceNotEnabled | ReasonCode::LicenceClassUnknown => ViolationCode::Licence,
        _ => ViolationCode::Rejected,
    }
}

/// Everything one candidate would bring onto the machine: its model file, and what its engine's
/// steps list — each as the bytes it downloads and the room it takes. A model file a file found
/// on this machine is, is adopted (spec F05, D-F05-46): it downloads nothing, and a link takes no
/// room. The steps list every file of a build by itself, its main file included, so what they say
/// stands in the place of the whole build's size (D-F09-169); that size, or the build's disk plan
/// where its main file is found, is only for a choice whose engine lists no step.
fn downloads_of(
    slot: &str,
    ranked: &RankedCandidate,
    knowledge: &dyn Knowledge,
    planner: &dyn Planner,
    into: &mut BTreeMap<String, (u64, u64)>,
) {
    let artifact = &ranked.candidate.artifact;
    if let Some(bytes) = ranked.candidate.weights_bytes {
        let adopted = knowledge
            .pin(artifact)
            .and_then(|pin| pin.download)
            .is_some_and(|facts| facts.found.is_some());
        let costs = adopted
            .then(|| planner.disk(artifact))
            .flatten()
            .map_or((bytes, bytes), |plan| {
                (plan.download_bytes, plan.disk_bytes)
            });
        into.insert(artifact.as_str().to_owned(), costs);
    }
    for step in knowledge.steps(&Serving::of(slot, ranked)).steps {
        for download in step.downloads {
            let found = knowledge
                .pin(&download.artifact)
                .and_then(|pin| pin.download)
                .and_then(|facts| facts.found);
            into.insert(
                download.artifact.as_str().to_owned(),
                arrives_and_kept(download.bytes, found.as_ref()),
            );
        }
    }
}

/// The hard-constraint check for one run.
pub struct Checker<'a> {
    /// The ranked candidates.
    pub board: &'a Board,
    /// The release, for the recipes' conditions.
    pub knowledge: &'a dyn Knowledge,
    /// The catalog, for the disk plan.
    pub planner: &'a dyn Planner,
    /// What the user ruled out.
    pub constraints: &'a Constraints,
    /// The slots, in the order they are decided (D-F09-96).
    pub slot_order: &'a [String],
    /// Which of them stay loaded (D-F09-95).
    pub residency: &'a Residency,
}

impl Checker<'_> {
    /// The slots planned before `slot` that have a choice, with that choice.
    fn earlier<'c>(
        &self,
        choices: &'c BTreeMap<String, String>,
        slot: &str,
    ) -> Vec<(&'c String, &RankedCandidate)> {
        self.slot_order
            .iter()
            .take_while(|held| held.as_str() != slot)
            .filter_map(|held| {
                let (name, candidate) = choices.get_key_value(held)?;
                Some((name, self.board.ranked(name, candidate)?))
            })
            .collect()
    }

    /// Whether `candidate` may be the choice of `slot` beside the choices of the slots planned
    /// before it. `None` means it may.
    ///
    /// A choice is judged against what was planned before it and never against what comes
    /// after, so that when two slots cannot both have what they chose, exactly one of them — the
    /// later — is sent back.
    pub fn check(
        &self,
        choices: &BTreeMap<String, String>,
        slot: &str,
        candidate: &str,
    ) -> Option<Violation> {
        let refuse = |code, detail: String| Some(Violation::new(code, slot, candidate, detail));
        let Some(ranked) = self.board.ranked(slot, candidate) else {
            return match self.board.kept_out(slot, candidate) {
                Some(out) => refuse(
                    out.reasons
                        .first()
                        .map_or(ViolationCode::Rejected, |reason| code_of(reason.code)),
                    out.reasons
                        .iter()
                        .map(|reason| reason.detail.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                None => refuse(
                    ViolationCode::Rejected,
                    "It is not a candidate for this slot on this machine.".to_owned(),
                ),
            };
        };
        let earlier = self.earlier(choices, slot);

        // What is loaded together has to fit together, device by device (D-F09-97): the
        // resident slots' claims together, and each on-demand slot's beside them — what the
        // slot's ranking was told the others hold (D-F09-96). The headroom is the device's,
        // once.
        let claims: BTreeMap<String, MemoryClaim> = earlier
            .iter()
            .filter_map(|(name, other)| Some(((*name).clone(), other.memory.claim()?)))
            .collect();
        let reserved = reserved_for(slot, self.residency, self.slot_order, &claims);
        for device in &ranked.memory.devices {
            let room = device.budget_bytes.saturating_sub(device.headroom_bytes);
            let others = bytes_on(&reserved, &device.device);
            let together = device.planned_bytes.saturating_add(others);
            if together > room {
                return if others == 0 {
                    refuse(
                        ViolationCode::DoesNotFit,
                        format!(
                            "It plans {} bytes on {}, where {room} bytes are usable.",
                            device.planned_bytes, device.device
                        ),
                    )
                } else {
                    refuse(
                        ViolationCode::Residency,
                        format!(
                            "With the slots planned before it, {together} bytes would be loaded \
                             on {}, where {room} bytes are usable.",
                            device.device
                        ),
                    )
                };
            }
        }

        // The recipes' own conditions, and the class of step the user allows.
        let steps = self.knowledge.steps(&Serving::of(slot, ranked));
        if let Some(blocker) = steps.blockers.first() {
            return refuse(
                blocker.code,
                format!("{}: {}", blocker.recipe, blocker.detail),
            );
        }
        if let Some(limit) = self.constraints.highest_safety
            && let Some(step) = steps.steps.iter().find(|step| step.safety > limit)
        {
            return refuse(
                ViolationCode::Constraint,
                format!(
                    "{} is a step of class {}, and this run allows nothing above {}.",
                    step.recipe,
                    step.safety.as_str(),
                    limit.as_str()
                ),
            );
        }

        self.check_disk(slot, &earlier, ranked)
            .map(|(code, detail)| Violation::new(code, slot, candidate, detail))
    }

    /// Whether everything the plan downloads fits where the models are kept, and inside the
    /// user's budget.
    fn check_disk(
        &self,
        slot: &str,
        earlier: &[(&String, &RankedCandidate)],
        ranked: &RankedCandidate,
    ) -> Option<(ViolationCode, String)> {
        let mut files = BTreeMap::new();
        for (name, other) in earlier {
            downloads_of(name, other, self.knowledge, self.planner, &mut files);
        }
        downloads_of(slot, ranked, self.knowledge, self.planner, &mut files);
        let total: u64 = files.values().map(|(download, _)| download).sum();
        let room: u64 = files.values().map(|(_, room)| room).sum();

        if let Some(budget) = self.constraints.disk_budget_bytes
            && total > budget
        {
            return Some((
                ViolationCode::Constraint,
                format!("The plan downloads {total} bytes, and this run allows {budget}."),
            ));
        }

        let plan = self.planner.disk(&ranked.candidate.artifact)?;
        if plan.fits == Some(false) {
            let detail = plan
                .problems
                .iter()
                .find(|problem| {
                    matches!(
                        problem.code,
                        DiskProblemCode::DoesNotFit | DiskProblemCode::StoreVolumeReadOnly
                    )
                })
                .map_or_else(
                    || "The model file does not fit where the models are kept.".to_owned(),
                    |problem| problem.detail.clone(),
                );
            return Some((ViolationCode::DiskSpace, detail));
        }
        // The one file fits. Everything together is this module's sum, against the free space
        // the disk plan reported for the store's volume — when it reported one.
        let free = plan.target.as_ref().and_then(|target| {
            plan.volumes
                .iter()
                .find(|volume| &volume.id == target)
                .and_then(|volume| volume.free_bytes)
        })?;
        (room > free).then(|| {
            (
                ViolationCode::DiskSpace,
                format!(
                    "The plan needs {room} bytes where the models are kept, and {free} bytes are \
                     free there."
                ),
            )
        })
    }

    /// Every slot's choice, checked in the order the slots are planned. At most one violation
    /// per slot.
    pub fn check_all(&self, choices: &BTreeMap<String, String>) -> Vec<Violation> {
        self.slot_order
            .iter()
            .filter_map(|slot| {
                let candidate = choices.get(slot)?;
                self.check(choices, slot, candidate)
            })
            .collect()
    }
}

/// The third wall (spec F09, D-F09-142): a model nobody has run is refused for a slot unless it
/// is the model the person named. A person's pick on the review is theirs to make, and is not
/// held to it; a brain's answer, the knowledge base's default and a re-plan are.
pub(crate) fn untested_wall(
    board: &Board,
    constraints: &Constraints,
    slot: &str,
    candidate: &str,
) -> Option<Violation> {
    let Some(ranked) = board.ranked(slot, candidate) else {
        // Not on the board: a build of the tier is known by its file's id, which is never allowed
        // unranked. Anything else is the hard constraints' to judge.
        let file = candidate.rsplit('/').next().unwrap_or(candidate);
        return fire_types::is_untested_pin(file).then(|| {
            Violation::new(
                ViolationCode::CandidateNotAskedFor,
                slot,
                candidate,
                "a build of a model nobody here has run, which this run did not rank".to_owned(),
            )
        });
    };
    let model = ranked.candidate.model.as_str();
    if !fire_types::is_untested_model(model)
        || constraints.model.as_deref() == Some(model)
        || constraints
            .models
            .get(slot)
            .is_some_and(|named| named == model)
    {
        return None;
    }
    Some(Violation::new(
        ViolationCode::CandidateNotAskedFor,
        slot,
        candidate,
        format!(
            "`{model}` is a model nobody here has run; only a person chooses one, by naming it or \
             by picking it on the review."
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{Blocker, EngineSteps};
    use crate::testing::{FixedKnowledge, FixedPlanner, ranking, ranking_in, ranking_with};
    use fire_types::{KbRef, PlanDownload, PlanStep, UndoKind};

    const SMALL: &str = "engine.example/small.file";

    /// Spec F09, D-F09-142: a ranking judges the tier only where the person asked.
    #[test]
    fn a_ranking_is_asked_for_the_tier_only_where_the_person_asked() {
        use fire_types::UntestedAsk;
        let mut constraints = Constraints::default();
        assert_eq!(constraints.untested_ask(), UntestedAsk::None);
        constraints.model = Some("model.example".to_owned());
        assert_eq!(
            constraints.untested_ask(),
            UntestedAsk::None,
            "a curated model"
        );
        constraints.model = Some("model.untested.solo.aaaaaaaa".to_owned());
        assert_eq!(
            constraints.untested_ask(),
            UntestedAsk::Named(KbRef::from("model.untested.solo.aaaaaaaa"))
        );
        constraints.untested = true;
        assert_eq!(constraints.untested_ask(), UntestedAsk::All);
        // Kept with the run, and read back.
        let again = Constraints::from_object(&constraints.to_object());
        assert!(again.untested);
        assert!(!Constraints::default().to_object().contains_key("untested"));
    }
    const LARGE: &str = "engine.example/large.file";

    fn order(slots: &[&str]) -> Vec<String> {
        slots.iter().map(|slot| (*slot).to_owned()).collect()
    }

    fn choices(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(slot, candidate)| ((*slot).to_owned(), (*candidate).to_owned()))
            .collect()
    }

    #[test]
    fn a_ranked_candidate_passes_and_one_the_ranking_kept_out_does_not() {
        let board = Board::new(vec![ranking(&["small"], &["huge"])]);
        let (knowledge, planner) = (FixedKnowledge::new(), FixedPlanner::roomy());
        let constraints = Constraints::default();
        let slots = order(&["text"]);
        let checker = Checker {
            board: &board,
            knowledge: &knowledge,
            planner: &planner,
            constraints: &constraints,
            slot_order: &slots,
            residency: &Residency::default(),
        };
        assert_eq!(checker.check(&BTreeMap::new(), "text", SMALL), None);

        let refused = checker
            .check(&BTreeMap::new(), "text", "engine.example/huge.file")
            .unwrap();
        assert_eq!(refused.code, ViolationCode::DoesNotFit);
        assert!(
            refused.detail.contains("does not fit"),
            "{}",
            refused.detail
        );

        let unknown = checker
            .check(&BTreeMap::new(), "text", "engine.example/other.file")
            .unwrap();
        assert_eq!(unknown.code, ViolationCode::Rejected);
    }

    #[test]
    fn two_slots_that_do_not_fit_together_send_the_later_one_back() {
        // A-F09-57. Each plans 600 of the 900 usable bytes of main memory: either alone fits.
        // Text is decided last (D-F09-96), so it is the one sent back.
        let text = ranking_with(&[("small", 80, 600)], &[]);
        let image = ranking_in("image", &[("large", 80, 600)]);
        let board = Board::new(vec![image, text]);
        let (knowledge, planner) = (FixedKnowledge::new(), FixedPlanner::roomy());
        let constraints = Constraints::default();
        let slots = order(&["image", "text"]);
        // Both resident: the two claims together.
        let residency = Residency {
            resident: order(&["text", "image"]),
            ..Residency::default()
        };
        let checker = Checker {
            board: &board,
            knowledge: &knowledge,
            planner: &planner,
            constraints: &constraints,
            slot_order: &slots,
            residency: &residency,
        };
        let both = choices(&[("text", SMALL), ("image", LARGE)]);
        let violations = checker.check_all(&both);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].slot, "text");
        assert_eq!(violations[0].code, ViolationCode::Residency);
        assert!(violations[0].detail.contains("1200 bytes"));
        // The first slot is never blamed for what comes after it.
        assert_eq!(checker.check(&both, "image", LARGE), None);

        // On demand, the image must fit beside the residents: text alone resident, the image
        // loaded beside it keeps the largest on-demand claim free, and 1200 still exceeds 900.
        let on_demand = Residency {
            resident: order(&["text"]),
            on_demand: order(&["image"]),
            ..Residency::default()
        };
        let checker = Checker {
            residency: &on_demand,
            ..checker
        };
        assert_eq!(
            checker.check(&both, "text", SMALL).map(|found| found.code),
            Some(ViolationCode::Residency)
        );
        // Two on-demand slots never count against each other: only one is loaded at a time.
        let two = Board::new(vec![
            ranking_in("image", &[("large", 80, 600)]),
            ranking_in("stt", &[("small", 80, 600)]),
        ]);
        let slots = order(&["image", "stt"]);
        let both_on_demand = Residency {
            resident: Vec::new(),
            on_demand: order(&["image", "stt"]),
            ..Residency::default()
        };
        let checker = Checker {
            board: &two,
            slot_order: &slots,
            residency: &both_on_demand,
            ..checker
        };
        let both = choices(&[("image", LARGE), ("stt", SMALL)]);
        assert_eq!(checker.check_all(&both), Vec::new());
    }

    #[test]
    fn what_does_not_fit_on_the_models_volume_is_refused() {
        let board = Board::new(vec![ranking_with(
            &[("small", 80, 200), ("large", 500, 300)],
            &[],
        )]);
        let knowledge = FixedKnowledge::new();
        let planner = FixedPlanner::with_free_bytes(100);
        let constraints = Constraints::default();
        let slots = order(&["text"]);
        let checker = Checker {
            board: &board,
            knowledge: &knowledge,
            planner: &planner,
            constraints: &constraints,
            slot_order: &slots,
            residency: &Residency::default(),
        };
        assert_eq!(checker.check(&BTreeMap::new(), "text", SMALL), None);
        let refused = checker.check(&BTreeMap::new(), "text", LARGE).unwrap();
        assert_eq!(refused.code, ViolationCode::DiskSpace);
    }

    /// D-F05-46: a model adopted by a link downloads nothing and takes no room, so a volume too
    /// full for its download does not refuse it.
    #[test]
    fn a_linked_adoption_is_not_refused_for_room_it_does_not_take() {
        let board = Board::new(vec![ranking_with(&[("large", 500, 300)], &[])]);
        let mut knowledge = FixedKnowledge::new();
        knowledge.found = Some(fire_types::FoundSource {
            store: KbRef::from("scan.example-models"),
            link: true,
        });
        let mut planner = FixedPlanner::with_free_bytes(100);
        planner.linked = vec![KbRef::from("large.file")];
        let constraints = Constraints::default();
        let slots = order(&["text"]);
        let checker = Checker {
            board: &board,
            knowledge: &knowledge,
            planner: &planner,
            constraints: &constraints,
            slot_order: &slots,
            residency: &Residency::default(),
        };
        assert_eq!(checker.check(&BTreeMap::new(), "text", LARGE), None);
    }

    #[test]
    fn free_space_nobody_reported_is_left_unjudged() {
        let board = Board::new(vec![ranking_with(&[("large", 500, 300)], &[])]);
        let knowledge = FixedKnowledge::new();
        let planner = FixedPlanner::with_unknown_free_space();
        let constraints = Constraints::default();
        let slots = order(&["text"]);
        let checker = Checker {
            board: &board,
            knowledge: &knowledge,
            planner: &planner,
            constraints: &constraints,
            slot_order: &slots,
            residency: &Residency::default(),
        };
        assert_eq!(
            checker.check(&BTreeMap::new(), "text", LARGE),
            None,
            "an unknown is not a refusal; the review carries the disk plan's own problem"
        );
    }

    #[test]
    fn the_users_budget_and_the_highest_class_of_step_are_enforced() {
        let board = Board::new(vec![ranking_with(&[("small", 80, 200)], &[])]);
        let mut knowledge = FixedKnowledge::new();
        knowledge.steps = EngineSteps {
            steps: vec![PlanStep {
                n: 0,
                recipe: KbRef::from("engine.example/install"),
                variant: Some("any".to_owned()),
                safety: SafetyClass::S3,
                consent: Vec::new(),
                downloads: vec![PlanDownload {
                    artifact: KbRef::from("engine.example.archive"),
                    bytes: 40,
                }],
                undo: UndoKind::Auto,
                elevated_because: None,
                with_grant: None,
                shared_by: Vec::new(),
            }],
            blockers: Vec::new(),
            actions: Vec::new(),
            preview: Vec::new(),
            variant: Some("any".to_owned()),
            bindings: std::collections::BTreeMap::new(),
            alternates: Vec::new(),
            unlisted: Vec::new(),
        };
        let planner = FixedPlanner::roomy();
        let slots = order(&["text"]);

        let tight = Constraints {
            disk_budget_bytes: Some(100),
            ..Constraints::default()
        };
        let refused = Checker {
            board: &board,
            knowledge: &knowledge,
            planner: &planner,
            constraints: &tight,
            slot_order: &slots,
            residency: &Residency::default(),
        }
        .check(&BTreeMap::new(), "text", SMALL)
        .unwrap();
        assert_eq!(refused.code, ViolationCode::Constraint);
        assert!(refused.detail.contains("120 bytes"), "{}", refused.detail);

        let careful = Constraints {
            highest_safety: Some(SafetyClass::S2),
            ..Constraints::default()
        };
        let refused = Checker {
            board: &board,
            knowledge: &knowledge,
            planner: &planner,
            constraints: &careful,
            slot_order: &slots,
            residency: &Residency::default(),
        }
        .check(&BTreeMap::new(), "text", SMALL)
        .unwrap();
        assert_eq!(refused.code, ViolationCode::Constraint);
        assert!(refused.detail.contains("class S3"), "{}", refused.detail);
    }

    #[test]
    fn a_recipes_own_condition_that_does_not_hold_refuses_the_choice() {
        let board = Board::new(vec![ranking(&["small"], &[])]);
        let mut knowledge = FixedKnowledge::new();
        knowledge.steps.blockers.push(Blocker {
            code: ViolationCode::Precondition,
            recipe: "engine.example/install".to_owned(),
            detail: "its condition over os.family does not hold on this machine".to_owned(),
        });
        let planner = FixedPlanner::roomy();
        let constraints = Constraints::default();
        let slots = order(&["text"]);
        let refused = Checker {
            board: &board,
            knowledge: &knowledge,
            planner: &planner,
            constraints: &constraints,
            slot_order: &slots,
            residency: &Residency::default(),
        }
        .check(&BTreeMap::new(), "text", SMALL)
        .unwrap();
        assert_eq!(refused.code, ViolationCode::Precondition);
    }

    /// The third wall decides from the file's id when the candidate is not on the board, so a build
    /// of the tier never passes unranked.
    #[test]
    fn a_build_of_the_tier_the_board_does_not_hold_is_refused() {
        let board = Board::new(vec![ranking(&["small"], &[])]);
        let constraints = Constraints::default();
        let unranked = format!("engine.example/candidate.bbbbbbbb.{}", "a".repeat(64));
        let refused = untested_wall(&board, &constraints, "text", &unranked).unwrap();
        assert_eq!(refused.code, ViolationCode::CandidateNotAskedFor);
        // A curated file the board does not hold is the hard constraints' to judge.
        assert!(untested_wall(&board, &constraints, "text", "engine.example/other.file").is_none());
        assert!(untested_wall(&board, &constraints, "text", SMALL).is_none());
    }

    #[test]
    fn constraints_round_trip_through_the_run_record() {
        let constraints = Constraints {
            disk_budget_bytes: Some(5),
            licence: LicenceConstraints::default(),
            highest_safety: Some(SafetyClass::S2),
            workload: Some("coding".to_owned()),
            // And the device a plan is pinned to (D-F09-110).
            device: Some("gpu:pci:0000:c1:00.0".to_owned()),
            // And the model named for the review (D-F09-113).
            model: Some("model.example".to_owned()),
            max_class: Some(SafetyClass::S4),
            // And that the person asked to see the models nobody has run (D-F09-142).
            untested: true,
            // And the models named for the other slots (D-F09-146).
            models: BTreeMap::from([("embeddings".to_owned(), "model.example-embed".to_owned())]),
        };
        assert_eq!(
            Constraints::from_object(&constraints.to_object()),
            constraints
        );
        assert_eq!(constraints.to_object()["device"], "gpu:pci:0000:c1:00.0");
        // The workload is kept in the run's record, so a resumed run ranks for the same one
        // (spec F09, D-F09-81, A-F09-45).
        assert_eq!(constraints.to_object()["workload"], "coding");
        assert_eq!(
            Constraints::from_object(&Object::new()),
            Constraints::default()
        );
    }
}
