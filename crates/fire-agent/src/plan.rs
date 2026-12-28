// SPDX-License-Identifier: Apache-2.0
//! The plan, and the data a review is drawn from (spec F09, D-F09-17 and D-F09-19).
//!
//! Two things are built here from the choices of a run. [`Plan`] is F01's document, written to
//! `plan.json` with its approval absent. [`Review`] is everything a surface needs to draw that
//! plan and nothing it has to compute: who chose what and why, the estimator's own record of
//! every candidate — chosen, ranked or kept out — the downloads with what their pins say, the
//! steps with their classes, and everything that was left unjudged with the reason.
//!
//! This is data, not rendering. No sentence here is laid out for a terminal or a browser, and the
//! steps are listed, never run: nothing in this crate takes a step and does something with it.

use std::collections::BTreeMap;

use fire_brain::BrainKind;
use fire_types::action::{Action, ActionPreview, DownloadNote};
use fire_types::kb::ConsentFlag;
use fire_types::{
    ChosenBy, DiskPlan, FilteredCandidate, Intent, KbRef, MachineId, Plan, PlanId, PlanSlot,
    PlanStep, PlanTotals, RankedCandidate, Ranking, Reason, ReasonCode, Residency, RunId,
    SCHEMA_VERSION, SafetyClass,
};
use serde::{Deserialize, Serialize};

use crate::board::{Board, candidate_id};
use crate::event::Rung;
use crate::ports::{Knowledge, Planner, Serving};
use crate::progress::{Progress, SlotOutcome};
use crate::question::Card;
use crate::residency::{bytes_on, is_resident};
use crate::stage::Stage;

/// Which brain made the plan, and how much it was asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct BrainUse {
    /// Which of the four kinds the run was started with.
    pub kind: BrainKind,
    /// Its model, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Why the run went on without it, when it did. The plan was then made from the knowledge
    /// base's defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced: Option<String>,
    /// How many calls the run made.
    pub calls: u32,
    /// Whether what a call carries leaves the machine with this kind of brain.
    pub leaves_machine: bool,
}

/// One of the knowledge base's prepared reasons, with its words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ReasonText {
    /// The reason's identifier.
    pub id: String,
    /// The reason, as the knowledge base words it. Empty when the release no longer carries it.
    pub text: String,
}

/// One reason the ranking kept candidates out, with how many it kept out and one of its
/// sentences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct KeptOutFor {
    /// The estimator's code.
    pub code: ReasonCode,
    /// How many candidates carry it.
    pub candidates: usize,
    /// The estimator's sentence for the first of them, with the figures that decided it.
    pub example: String,
}

/// Why a slot has no choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Undecided {
    /// The code of why.
    pub cause: String,
    /// The knowledge base's reason, when a brain abstained with one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ReasonText>,
    /// How many candidates the catalog holds for the slot on this machine.
    #[serde(default)]
    pub candidates: usize,
    /// Why the ranking kept them out, the commonest reason first. A candidate kept out for two
    /// reasons is counted under both.
    #[serde(default)]
    pub kept_out_for: Vec<KeptOutFor>,
    /// The nearest intent for which the ranking offers a candidate for this slot, when nothing
    /// met the intent that was asked for. It is named, never substituted: the plan is not made
    /// for an intent the user did not ask for (D-F09-33).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nearest_intent: Option<Intent>,
}

/// Why a ranking kept its candidates out, the commonest reason first.
fn kept_out_for(ranking: &Ranking) -> Vec<KeptOutFor> {
    let mut found: Vec<KeptOutFor> = Vec::new();
    for filtered in &ranking.filtered {
        for reason in &filtered.reasons {
            match found.iter_mut().find(|held| held.code == reason.code) {
                Some(held) => held.candidates += 1,
                None => found.push(KeptOutFor {
                    code: reason.code,
                    candidates: 1,
                    example: reason.detail.clone(),
                }),
            }
        }
    }
    // The commonest first; between equals the order the estimator met them in, which is stable.
    found.sort_by_key(|kept| std::cmp::Reverse(kept.candidates));
    found
}

/// A ranked candidate that was not chosen, with the identifier a pick names it by.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Ranked {
    /// The candidate's identifier.
    pub id: String,
    /// The estimator's record of it: memory, speed, score and why it is where it is.
    #[serde(flatten)]
    pub ranked: RankedCandidate,
    /// For a build of a model nobody has run: where it is from, and its licence as the tier
    /// states it (spec F09, D-F09-142). Absent for every curated candidate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untested: Option<fire_types::Untested>,
}

/// A candidate the ranking kept out, with every reason.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct KeptOut {
    /// The candidate's identifier.
    pub id: String,
    /// The estimator's record of it, with its reasons and as much of its plan as was worked out.
    #[serde(flatten)]
    pub filtered: FilteredCandidate,
    /// For a build of a model nobody has run: where it is from, and its licence as the tier
    /// states it (spec F09, D-F09-142). Absent for every curated candidate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untested: Option<fire_types::Untested>,
}

/// A choice the hard-constraint check refused on the way to the plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RefusedChoice {
    /// The candidate.
    pub candidate: String,
    /// The violation's code.
    pub violation: String,
    /// Where a recipe refused it: the recipe, the action's code as F04 spells it, and the
    /// sentence (spec F09, D-F09-46). Absent for every other violation, whose figures the slot
    /// carries elsewhere, and in a review written by a build that did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// One slot of the review.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SlotReview {
    /// The slot.
    pub slot: String,
    /// What the model is for: the workload the slot was ranked for (spec F09, D-F09-81).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workload: Option<String>,
    /// The task quality was judged for, when it was (spec F06, D-F06-44).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The chosen candidate, when the slot has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<Ranked>,
    /// Who chose it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen_by: Option<ChosenBy>,
    /// On which rung of the ladder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rung: Option<Rung>,
    /// The reason, in one sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Why the slot has no choice, when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undecided: Option<Undecided>,
    /// The other candidates that passed every filter, in rank order. Any of them can be picked.
    #[serde(default)]
    pub others: Vec<Ranked>,
    /// The candidates the ranking kept out, each with every reason.
    #[serde(default)]
    pub kept_out: Vec<KeptOut>,
    /// What stood in the way of the ranking as a whole.
    #[serde(default)]
    pub problems: Vec<Reason>,
    /// The reason a brain abstained with, when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abstained: Option<ReasonText>,
    /// The two candidates two samples named, when they differed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    // Described as exactly two places rather than as a tuple: the setup view's generator reads
    // a fixed length and does not read `prefixItems` yet. The document is unchanged.
    #[schemars(with = "Option<[Option<String>; 2]>")]
    pub tied: Option<(String, Option<String>)>,
    /// The questions that were asked and that nobody answered.
    #[serde(default)]
    pub unanswered: Vec<Card>,
    /// The choices the hard-constraint check refused on the way.
    #[serde(default)]
    pub refused: Vec<RefusedChoice>,
    /// Whether the slot stays loaded or is loaded on demand, in a plan of several slots (spec
    /// F09, D-F09-101). Absent in a plan of one slot, which is resident as every plan before
    /// M6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub residency: Option<SlotResidency>,
}

/// Whether a slot of a plan of several stays loaded (spec F09, D-F09-95).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SlotResidency {
    /// Loaded with the plan, and never let go for room.
    Resident,
    /// Loaded when a request asks for it, and let go when idle or when another needs the room.
    OnDemand,
}

/// One device of a plan of several slots, as the review shows it (spec F09, D-F09-101): what the
/// plan may use there, what the resident slots hold, the largest on-demand slot beside them and
/// what is left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DeviceShare {
    /// The device: `ram`, or a card's stable id.
    pub device: String,
    /// What the plan's slots may hold there together: its usable memory less its headroom, as
    /// the rankings planned against it.
    pub budget_bytes: u64,
    /// What the resident slots' plans hold there.
    pub resident_bytes: u64,
    /// The largest plan of an on-demand slot there: what must fit beside the residents.
    pub largest_on_demand_bytes: u64,
    /// What is left when the residents and the largest on-demand slot are loaded.
    pub left_bytes: u64,
}

/// What a download is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DownloadFor {
    /// A slot's model file.
    Model,
    /// Something one of the steps lists.
    Step,
}

/// One download of the plan, with what the release's pin says about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Download {
    /// The artifact.
    pub artifact: KbRef,
    /// Its size in bytes.
    pub bytes: u64,
    /// What it is for.
    pub what: DownloadFor,
    /// The licence, as the pin words it. Absent when the release has no pin for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence: Option<String>,
    /// The hosts it would come from.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Whether the user has to accept a licence first. Absent means **not known** — the release
    /// has no pin for the artifact, or the pin does not say — and never "no" (D-F09-40).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_acceptance: Option<bool>,
    /// Whether the host hands it only to an account that accepted the publisher's terms. Absent
    /// means not known, and never "no".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gated: Option<bool>,
    /// What it costs against this machine's volumes, for a model file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk: Option<DiskPlan>,
    /// The consent flags this download raises on this machine, as the executor's own consent
    /// check computes them (spec F09, D-F09-48). Empty: none that could be judged — beside an
    /// entry of `not_known`, that is not "none".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub consent: Vec<fire_types::kb::ConsentFlag>,
    /// Whether the licence restricts what the result may be used for. Absent: the pin does
    /// not state it, which is never read as "no restriction".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restricted: Option<fire_types::kb::Restriction>,
    /// What is not known about this download, each with its code. Empty: nothing is unknown,
    /// or the review was written by a build that did not say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_known: Vec<DownloadNote>,
    /// The file found on this machine that this pin is, adopted in place of the download (spec
    /// F05, D-F05-46): the store it was found in, and whether it is linked or copied. Absent: it
    /// is downloaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<fire_types::FoundSource>,
}

/// What the plan's downloads arrive as and take on disk (spec F05): a file is kept as it
/// arrives, so what is downloaded is what is on disk — except a file found on this machine and
/// adopted in its place (D-F05-46), which arrives from nowhere and, linked, takes no room.
fn download_and_disk(downloads: &[Download]) -> (u64, u64) {
    downloads.iter().fold((0, 0), |(download, disk), row| {
        let (arrives, kept) = arrives_and_kept(row.bytes, row.found.as_ref());
        (download + arrives, disk + kept)
    })
}

/// What one file of `bytes` downloads and the room it takes, by the file found on this machine
/// it is, when it is one. The plan's totals and the limits of a run both count by this
/// (D-F09-169).
pub(crate) fn arrives_and_kept(bytes: u64, found: Option<&fire_types::FoundSource>) -> (u64, u64) {
    match found {
        None => (bytes, bytes),
        Some(found) if found.link => (0, 0),
        Some(_) => (0, bytes),
    }
}

/// Something a reader of the review must know that is not about one slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Note {
    /// A stable code.
    pub code: String,
    /// One sentence. Fire's own interface text.
    pub detail: String,
}

/// A pick the hard-constraint check refused (D-F09-18): what was picked, why it was refused, and
/// the estimator's record of it, so "what would this model do here" is answered either way.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct RefusedPick {
    /// The slot.
    pub slot: String,
    /// The model that was picked.
    pub model: KbRef,
    /// The violation's code.
    pub violation: String,
    /// One sentence saying why.
    pub detail: String,
    /// The model's candidates the ranking kept out, with their fit and estimate where the
    /// estimator got that far.
    #[serde(default)]
    pub kept_out: Vec<KeptOut>,
    /// The model's best-ranked candidate, when one passed the ranking and failed a later check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ranked: Option<Ranked>,
}

/// Everything a surface needs to draw a plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Review {
    /// Whether every slot has a choice. A plan that leaves one undecided is still a document
    /// worth reading, and is not a plan to carry out.
    pub outcome: ReviewOutcome,
    /// For each slot left undecided: what was asked for and could not be met, why, and what
    /// could. Sentences for a person, made from the figures the review also carries as data.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub explanation: Vec<String>,
    /// The run.
    pub run_id: RunId,
    /// The stage the run stands in.
    pub stage: String,
    /// The intent the plan serves.
    pub intent: Intent,
    /// The release of the knowledge base the plan was made from.
    pub kb_release: u64,
    /// The hash of the machine profile the plan was made for.
    pub profile_hash: String,
    /// The hardware class the release's rules derive for that machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware_class: Option<String>,
    /// Which brain made it, and how much it was asked.
    pub brain: BrainUse,
    /// One entry per slot, in the order they were planned.
    pub slots: Vec<SlotReview>,
    /// Everything the plan downloads.
    pub downloads: Vec<Download>,
    /// The steps, in the order they would run. Listed, never run.
    pub steps: Vec<PlanStep>,
    /// The actions the steps resolve to, in the order they would run: what a person is shown
    /// of each before consent, derived from the very action that would run (spec F09,
    /// D-F09-47). Absent — written as no field at all — when the plan lists none: a slot is
    /// undecided, the engine has no recipe, or the review was written by a build that resolved
    /// none. It is never an empty list that means "nothing would be done".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ActionPreview>,
    /// The class the plan was made at: the highest an action of its list may have, which an
    /// approval of it grants (spec F09, D-F09-75, D-F09-114). Absent: the review was written by
    /// a build that did not state it, which is never read as S2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant: Option<SafetyClass>,
    /// Every consent flag an approval of this plan needs, each with the actions that need it,
    /// in the order the list first needs them: one checkbox of the approval each, so a view
    /// counts nothing (spec F09, D-F09-114). The flags an alternate the plan lists needs are
    /// here too, because an approval covers the alternates (spec F04, D-F04-133). Empty: the
    /// plan needs none. Absent: the review was written by a build that did not state them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consents: Option<Vec<ConsentNeed>>,
    /// Sums over the plan.
    pub totals: PlanTotals,
    /// What a reader must know that is not about one slot.
    #[serde(default)]
    pub notes: Vec<Note>,
    /// The last pick that was refused, when one was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused_pick: Option<RefusedPick>,
    /// Per device a plan of several slots uses, what is held there and what is left (spec
    /// F09, D-F09-101). Empty in a plan of one slot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<DeviceShare>,
    /// Why the policy in force did not approve the plan, where it approves by itself and the
    /// local API's host asked it (spec F19, D-F19-85): laid into the review right after the
    /// refusal, so that the page shows it beside the approval and on each step it left to a
    /// person. Absent: no policy was asked of this plan, or it approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_refusal: Option<crate::policy::PolicyRefusal>,
    /// The plan as it is written to `plan.json`: unapproved.
    pub plan: Plan,
}

/// One consent flag an approval of the plan needs, with every action that needs it (spec F09,
/// D-F09-114; F12's `AR-F09-26`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ConsentNeed {
    /// The flag.
    pub flag: ConsentFlag,
    /// The actions of the plan's list that need it, by their number, in order. Empty: only an
    /// alternate needs it.
    pub actions: Vec<u32>,
    /// The alternates the plan lists whose actions need it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternates: Vec<AlternateNeed>,
}

/// An alternate of the plan whose actions need a consent flag (spec F04, D-F04-133).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AlternateNeed {
    /// The alternate's recipe.
    pub recipe: KbRef,
    /// The step of the selected variant whose failure it follows.
    pub step: String,
    /// The id of the declared alternative.
    pub alt: String,
    /// The numbers of its actions that need the flag, as the alternate numbers them (from 1).
    pub actions: Vec<u32>,
}

/// The consent flags an approval of a list and its alternates needs, each with what needs it,
/// in the order the list first needs them, then the alternates (D-F09-114). It is the set
/// `fire setup` asks `--consent` for: the list's flags and every alternate's.
pub fn consents_needed(
    actions: &[ActionPreview],
    alternates: &[fire_types::Alternate],
) -> Vec<ConsentNeed> {
    fn need_of(needs: &mut Vec<ConsentNeed>, flag: ConsentFlag) -> &mut ConsentNeed {
        let at = needs
            .iter()
            .position(|held| held.flag == flag)
            .unwrap_or_else(|| {
                needs.push(ConsentNeed {
                    flag,
                    actions: Vec::new(),
                    alternates: Vec::new(),
                });
                needs.len() - 1
            });
        &mut needs[at]
    }
    fn once(numbers: &mut Vec<u32>, n: u32) {
        if !numbers.contains(&n) {
            numbers.push(n);
        }
    }
    let mut needs: Vec<ConsentNeed> = Vec::new();
    for action in actions {
        for flag in &action.consent {
            once(&mut need_of(&mut needs, *flag).actions, action.n);
        }
    }
    for alternate in alternates {
        for action in &alternate.actions {
            for flag in &action.consent {
                let need = need_of(&mut needs, *flag);
                let at = need
                    .alternates
                    .iter()
                    .position(|held| {
                        held.recipe == alternate.recipe
                            && held.step == alternate.step
                            && held.alt == alternate.alt
                    })
                    .unwrap_or_else(|| {
                        need.alternates.push(AlternateNeed {
                            recipe: alternate.recipe.clone(),
                            step: alternate.step.clone(),
                            alt: alternate.alt.clone(),
                            actions: Vec::new(),
                        });
                        need.alternates.len() - 1
                    });
                once(&mut need.alternates[at].actions, action.n);
            }
        }
    }
    needs
}

/// How a review ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewOutcome {
    /// Every slot has a choice.
    Planned,
    /// A slot was left undecided: nothing met what was asked for on this machine.
    PlanIncomplete,
}

impl ReviewOutcome {
    /// The outcome as it is written.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::PlanIncomplete => "plan_incomplete",
        }
    }
}

/// A code as it is written in a document.
fn word<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// For each slot the plan leaves undecided: what was asked for and could not be met, why, and
/// what could (D-F09-33). Fire's own words around the estimator's codes and sentences; no
/// command of any one interface is named, so that every view can show the same lines.
fn explanation(intent: Intent, slots: &[SlotReview]) -> Vec<String> {
    use std::fmt::Write as _;

    let mut lines = Vec::new();
    for slot in slots {
        let Some(undecided) = &slot.undecided else {
            continue;
        };
        let mut line = format!(
            "Nothing meets the intent `{}` for the {} slot on this machine.",
            intent.as_str(),
            slot.slot
        );
        if undecided.candidates == 0 {
            line.push_str(" This release of the knowledge base holds no candidate for it.");
        }
        for reason in &undecided.kept_out_for {
            let _ = write!(
                line,
                " {} of {} candidates: {}.",
                reason.candidates,
                undecided.candidates,
                word(&reason.code)
            );
        }
        if let Some(first) = undecided.kept_out_for.first() {
            let _ = write!(line, " For example: {}", first.example);
        }
        if undecided.kept_out_for.is_empty() && undecided.candidates > 0 {
            let _ = write!(
                line,
                " No candidate passed the checks ({}).",
                undecided.cause
            );
        }
        if let Some(detail) = slot
            .refused
            .iter()
            .find_map(|refused| refused.detail.as_deref())
        {
            let _ = write!(
                line,
                " A recipe the choice needs is not offered on this machine: {detail}"
            );
        }
        match undecided.nearest_intent {
            Some(nearest) => {
                let _ = write!(
                    line,
                    " The nearest intent with a candidate here is `{}`. Fire did not plan for it \
                     in your place.",
                    nearest.as_str()
                );
            }
            None if !undecided.kept_out_for.is_empty() => {
                line.push_str(" No other intent has a candidate for it on this machine either.");
            }
            None => {}
        }
        lines.push(line);
    }
    lines
}

impl Review {
    /// Whether every slot of the plan has a choice.
    pub fn is_complete(&self) -> bool {
        self.slots.iter().all(|slot| slot.chosen.is_some())
    }
}

/// The ids and inputs a plan is stamped with.
#[derive(Debug, Clone)]
pub struct PlanIds {
    /// The plan's id.
    pub plan_id: PlanId,
    /// The run.
    pub run_id: RunId,
    /// The machine.
    pub machine_id: MachineId,
    /// The release the plan is made from.
    pub kb_release: u64,
    /// The hash of the profile it is made for.
    pub profile_hash: String,
    /// The intent it serves.
    pub intent: Intent,
}

/// What the review says besides the plan itself.
#[derive(Debug, Clone)]
pub struct ReviewHead {
    /// The stage the run stands in.
    pub stage: Stage,
    /// The hardware class of the machine.
    pub hardware_class: Option<String>,
    /// Which brain made the plan.
    pub brain: BrainUse,
    /// The last pick that was refused.
    pub refused_pick: Option<RefusedPick>,
}

/// What a plan lists: its steps, the actions they resolve to, and what is shown of each.
#[derive(Default)]
struct Listed {
    steps: Vec<PlanStep>,
    actions: Vec<Action>,
    preview: Vec<ActionPreview>,
    /// The variants a failed step may switch to without a new review (spec F04, D-F04-133).
    alternates: Vec<fire_types::Alternate>,
    /// The declared switches that are not listed, each with why.
    unlisted: Vec<String>,
}

/// The choices of a run, with everything a plan and a review are built from.
pub struct Planning<'a> {
    /// The ranked candidates.
    pub board: &'a Board,
    /// Where the run stands.
    pub progress: &'a Progress,
    /// The release.
    pub knowledge: &'a dyn Knowledge,
    /// The catalog.
    pub planner: &'a dyn Planner,
    /// The slots, in the order they are planned.
    pub slot_order: &'a [String],
    /// Per slot that nothing was ranked for: the nearest intent that does rank something.
    pub nearest: &'a BTreeMap<String, Intent>,
    /// Which slots stay loaded (D-F09-95).
    pub residency: &'a Residency,
    /// Whether no residency rule of the release held, and the fallback applied.
    pub residency_fallback: bool,
}

impl Planning<'_> {
    /// The ranked candidate a slot chose, with who chose it, on which rung and why.
    fn chosen(&self, slot: &str) -> Option<(&RankedCandidate, ChosenBy, Rung, String)> {
        match self.progress.slot(slot).outcome? {
            SlotOutcome::Chosen {
                candidate,
                by,
                rung,
                why,
            } => Some((self.board.ranked(slot, &candidate)?, by, rung, why)),
            SlotOutcome::Undecided { .. } => None,
        }
    }

    /// What the plan lists, for every slot that has a choice, in the order the slots were
    /// planned: an engine's own recipes once, then for each slot its model and what serves it
    /// (spec F09, D-F09-44). The steps and the actions are each numbered from 1.
    fn listed(&self) -> Listed {
        let mut listed = Listed::default();
        let mut engines: Vec<KbRef> = Vec::new();
        // Where each engine's first slot put its steps, and which slot that was (D-F09-98).
        let mut first: BTreeMap<KbRef, (std::ops::Range<usize>, String)> = BTreeMap::new();
        for slot in self.slot_order {
            let Some((ranked, ..)) = self.chosen(slot) else {
                continue;
            };
            let mut serving = Serving::of(slot, ranked);
            serving.with_engine = !engines.contains(&serving.engine);
            serving.first = u32::try_from(listed.actions.len())
                .unwrap_or(u32::MAX)
                .saturating_add(1);
            engines.push(serving.engine.clone());
            let found = self.knowledge.steps(&serving);
            let at = listed.steps.len();
            if serving.with_engine {
                first.insert(
                    serving.engine.clone(),
                    (at..at + found.steps.len(), slot.clone()),
                );
            } else if let Some((range, by)) = first.get(&serving.engine) {
                // The engine's own steps of its first slot serve this one too: listed once, at
                // their first place, and the review says which slots share them (D-F09-98).
                let own: Vec<&KbRef> = found.steps.iter().map(|step| &step.recipe).collect();
                let prefix = format!("{}/", serving.engine);
                for step in &mut listed.steps[range.clone()] {
                    if step.recipe.as_str().starts_with(&prefix) && !own.contains(&&step.recipe) {
                        if step.shared_by.is_empty() {
                            step.shared_by.push(by.clone());
                        }
                        step.shared_by.push(slot.clone());
                    }
                }
            }
            listed.steps.extend(found.steps);
            listed.actions.extend(found.actions);
            listed.preview.extend(found.preview);
            listed.alternates.extend(found.alternates);
            listed.unlisted.extend(found.unlisted);
        }
        for (step, n) in listed.steps.iter_mut().zip(1_u32..) {
            step.n = n;
        }
        // Half a list is not shown as a list: the actions are a plan's only when every slot
        // has a choice (D-F09-47).
        if !self
            .slot_order
            .iter()
            .all(|slot| self.chosen(slot).is_some())
        {
            listed.actions.clear();
            listed.preview.clear();
            listed.alternates.clear();
            listed.unlisted.clear();
        }
        listed
    }

    /// Every download of the plan: each slot's model file, then what the steps list. An artifact
    /// is listed once.
    fn downloads(&self, steps: &[PlanStep]) -> Vec<Download> {
        let mut downloads: Vec<Download> = Vec::new();
        let mut add = |artifact: &KbRef, bytes: Option<u64>, what: DownloadFor| {
            if downloads.iter().any(|held| &held.artifact == artifact) {
                return;
            }
            let pin = self.knowledge.pin(artifact);
            let facts = pin.as_ref().and_then(|pin| pin.download.as_ref());
            let Some(bytes) = bytes.or_else(|| pin.as_ref().map(|pin| pin.bytes)) else {
                // A file whose size nobody states cannot be listed with one. The ranking keeps
                // such a file out, so this is a step's download the release has no pin for.
                return;
            };
            downloads.push(Download {
                artifact: artifact.clone(),
                bytes,
                what,
                licence: pin.as_ref().map(|pin| pin.licence.clone()),
                hosts: pin.as_ref().map_or_else(Vec::new, |pin| pin.hosts.clone()),
                requires_acceptance: pin.as_ref().and_then(|pin| pin.requires_acceptance),
                gated: pin.as_ref().and_then(|pin| pin.gated),
                consent: facts.map_or_else(Vec::new, |facts| facts.flags.clone()),
                restricted: facts.and_then(|facts| facts.restricted),
                not_known: facts.map_or_else(Vec::new, |facts| facts.notes.clone()),
                found: facts.and_then(|facts| facts.found.clone()),
                disk: matches!(what, DownloadFor::Model)
                    .then(|| self.planner.disk(artifact))
                    .flatten(),
            });
        };
        for slot in self.slot_order {
            if let Some((ranked, ..)) = self.chosen(slot) {
                let artifact = &ranked.candidate.artifact;
                // The steps list every file of a build by itself, and a candidate's size is the
                // whole build's (D-F09-169): the row of its main file has that file's bytes. A
                // plan without such a step has the build's size and no more to say.
                let its_own = steps
                    .iter()
                    .flat_map(|step| &step.downloads)
                    .find(|download| &download.artifact == artifact)
                    .map(|download| download.bytes);
                let bytes = its_own.or(ranked.candidate.weights_bytes);
                add(artifact, bytes, DownloadFor::Model);
            }
        }
        for step in steps {
            for download in &step.downloads {
                add(&download.artifact, Some(download.bytes), DownloadFor::Step);
            }
        }
        downloads
    }

    /// The plan as F01 keeps it. Its approval is absent, and nothing in this crate can set it.
    pub fn plan(&self, ids: PlanIds) -> Plan {
        let slots = self
            .slot_order
            .iter()
            .filter_map(|slot| {
                let (ranked, by, _, why) = self.chosen(slot)?;
                Some(PlanSlot {
                    slot: slot.clone(),
                    engine: ranked.candidate.engine.clone(),
                    // The variant of the engine's install recipe for this machine. A release
                    // with no recipe for the engine has none to name, and none is written: an
                    // empty string would be a value where there is none (D-F09-43).
                    variant: self.knowledge.steps(&Serving::of(slot, ranked)).variant,
                    model: ranked.candidate.model.clone(),
                    artifact: ranked.candidate.artifact.clone(),
                    context: ranked.memory.context,
                    placement: ranked.memory.placement_map(),
                    // The generation speed of text, or the slot's own figure (F06, D-F06-64).
                    estimate: ranked.to_estimate()?,
                    chosen_by: by,
                    why,
                })
            })
            .collect();
        let listed = self.listed();
        let steps = listed.steps;
        let (download_bytes, disk_bytes) = download_and_disk(&self.downloads(&steps));
        // The S3 and S4 actions, and the restarts the list can foresee (spec F04, D-F04-78;
        // D-F09-79): both are counts Fire makes from the actions, never estimates.
        let elevations = if listed.actions.is_empty() {
            steps
                .iter()
                .filter(|step| step.safety >= SafetyClass::S3)
                .count()
        } else {
            listed
                .actions
                .iter()
                .filter(|action| action.safety() >= SafetyClass::S3)
                .count()
        };
        let reboots = (!listed.actions.is_empty()).then(|| {
            let foreseen = listed
                .actions
                .iter()
                .filter(|action| fire_recipe::may_restart(action.body()))
                .count();
            u32::try_from(foreseen).unwrap_or(u32::MAX)
        });
        Plan {
            schema_version: SCHEMA_VERSION,
            plan_id: ids.plan_id,
            run_id: ids.run_id,
            machine_id: ids.machine_id,
            kb_release: ids.kb_release,
            profile_hash: ids.profile_hash,
            intent: ids.intent,
            slots,
            totals: PlanTotals {
                download_bytes,
                disk_bytes,
                elevations: u32::try_from(elevations).unwrap_or(u32::MAX),
                // The expected time is not worked out: no index of the release states it. It is
                // absent — never nought, which would be an answer — and the review says so.
                // A plan that lists no action has no restart counted either.
                reboots,
                minutes: None,
            },
            steps,
            // Which slots stay loaded: the release's rule restricted to the plan's slots
            // (D-F09-95). A plan of `text` alone states none, as before.
            residency: self.residency.clone(),
            approval: None,
            // The digest of the action list the review shows (spec F04, D-F04-20). A plan that
            // lists no action states none, and is not a plan anything will carry out.
            actions_sha256: (!listed.actions.is_empty())
                .then(|| fire_recipe::digest(&listed.actions)),
            // What a failed step may switch to without a new review, and their digest; neither
            // is written when there is none, so a plan without one is the plan of before
            // (spec F04, D-F04-133).
            alternates_sha256: (!listed.alternates.is_empty())
                .then(|| fire_recipe::alternates_digest(&listed.alternates)),
            alternates: listed.alternates,
        }
    }

    fn reason_text(&self, id: &str) -> ReasonText {
        ReasonText {
            id: id.to_owned(),
            text: self
                .knowledge
                .reasons()
                .into_iter()
                .find(|reason| reason.id == id)
                .map(|reason| reason.text)
                .unwrap_or_default(),
        }
    }

    /// What a recipe said when it refused `candidate` for `slot`. The release and the machine
    /// are the ones the choice was refused on, so asking again gives the same answer.
    fn recipe_refusal(&self, slot: &str, candidate: &str, violation: &str) -> Option<String> {
        if violation != crate::violation::ViolationCode::Recipe.as_str() {
            return None;
        }
        let ranked = self.board.ranked(slot, candidate)?;
        let blocker = self
            .knowledge
            .steps(&Serving::of(slot, ranked))
            .blockers
            .into_iter()
            .next()?;
        Some(format!("{}: {}", blocker.recipe, blocker.detail))
    }

    fn slot_review(&self, slot: &str) -> SlotReview {
        let held = self.progress.slot(slot);
        let chosen = self.chosen(slot);
        let chosen_id = chosen
            .as_ref()
            .map(|(ranked, ..)| candidate_id(&ranked.candidate));
        let ranking = self.board.ranking(slot);
        SlotReview {
            slot: slot.to_owned(),
            workload: ranking.and_then(|ranking| ranking.workload.clone()),
            task: ranking.and_then(|ranking| ranking.task.clone()),
            chosen: chosen.as_ref().map(|(ranked, ..)| Ranked {
                id: candidate_id(&ranked.candidate),
                ranked: (*ranked).clone(),
                untested: self.knowledge.untested(&ranked.candidate.artifact),
            }),
            chosen_by: chosen.as_ref().map(|(_, by, ..)| *by),
            rung: chosen.as_ref().map(|(_, _, rung, _)| *rung),
            why: chosen.as_ref().map(|(.., why)| why.clone()),
            undecided: match &held.outcome {
                Some(SlotOutcome::Undecided { cause, reason }) => Some(Undecided {
                    cause: cause.clone(),
                    reason: reason.as_deref().map(|id| self.reason_text(id)),
                    candidates: ranking
                        .map_or(0, |ranking| ranking.ranked.len() + ranking.filtered.len()),
                    kept_out_for: ranking.map_or_else(Vec::new, kept_out_for),
                    nearest_intent: self.nearest.get(slot).copied(),
                }),
                _ => None,
            },
            others: ranking.map_or_else(Vec::new, |ranking| {
                ranking
                    .ranked
                    .iter()
                    .map(|ranked| Ranked {
                        id: candidate_id(&ranked.candidate),
                        ranked: ranked.clone(),
                        untested: self.knowledge.untested(&ranked.candidate.artifact),
                    })
                    .filter(|ranked| Some(&ranked.id) != chosen_id.as_ref())
                    .collect()
            }),
            kept_out: ranking.map_or_else(Vec::new, |ranking| {
                ranking
                    .filtered
                    .iter()
                    .map(|filtered| KeptOut {
                        id: candidate_id(&filtered.candidate),
                        filtered: filtered.clone(),
                        untested: self.knowledge.untested(&filtered.candidate.artifact),
                    })
                    .collect()
            }),
            problems: ranking.map_or_else(Vec::new, |ranking| ranking.problems.clone()),
            abstained: held.abstained.as_deref().map(|id| self.reason_text(id)),
            tied: held.disagreement.clone(),
            unanswered: held.unanswered.clone(),
            refused: held
                .refused
                .iter()
                .map(|(candidate, violation)| RefusedChoice {
                    candidate: candidate.clone(),
                    violation: violation.clone(),
                    detail: self.recipe_refusal(slot, candidate, violation),
                })
                .collect(),
            residency: (self.slot_order.len() > 1).then(|| {
                if is_resident(self.residency, slot) {
                    SlotResidency::Resident
                } else {
                    SlotResidency::OnDemand
                }
            }),
        }
    }

    /// Per device the chosen slots use, what the residents hold, the largest on-demand slot
    /// beside them and what is left (D-F09-101). Empty for one slot.
    fn devices(&self) -> Vec<DeviceShare> {
        if self.slot_order.len() < 2 {
            return Vec::new();
        }
        let mut claims = BTreeMap::new();
        let mut budgets: BTreeMap<String, u64> = BTreeMap::new();
        for slot in self.slot_order {
            let Some((ranked, ..)) = self.chosen(slot) else {
                continue;
            };
            for device in &ranked.memory.devices {
                budgets
                    .entry(device.device.clone())
                    .or_insert_with(|| device.budget_bytes.saturating_sub(device.headroom_bytes));
            }
            if let Some(claim) = ranked.memory.claim() {
                claims.insert(slot.clone(), claim);
            }
        }
        let residents: Vec<fire_types::service::MemoryClaim> = self
            .slot_order
            .iter()
            .filter(|slot| is_resident(self.residency, slot))
            .filter_map(|slot| claims.get(slot).cloned())
            .collect();
        // Each on-demand slot's claim, `text` among them when it is on demand.
        let largest: Vec<fire_types::service::MemoryClaim> = self
            .slot_order
            .iter()
            .filter(|slot| !is_resident(self.residency, slot))
            .filter_map(|slot| claims.get(slot).cloned())
            .collect();
        budgets
            .into_iter()
            .map(|(device, budget_bytes)| {
                let resident_bytes = bytes_on(&residents, &device);
                let largest_on_demand_bytes = largest
                    .iter()
                    .map(|claim| bytes_on(std::slice::from_ref(claim), &device))
                    .max()
                    .unwrap_or_default();
                DeviceShare {
                    left_bytes: budget_bytes
                        .saturating_sub(resident_bytes)
                        .saturating_sub(largest_on_demand_bytes),
                    device,
                    budget_bytes,
                    resident_bytes,
                    largest_on_demand_bytes,
                }
            })
            .collect()
    }

    /// What a reader must know that is not about one slot.
    fn notes(plan: &Plan, downloads: &[Download], brain: &BrainUse) -> Vec<Note> {
        let mut notes = Vec::new();
        if let Some(cause) = &brain.replaced {
            notes.push(Note {
                code: "brain_replaced".to_owned(),
                detail: format!(
                    "The brain could not be used ({cause}), so this plan was made from the \
                     knowledge base's defaults."
                ),
            });
        }
        let mut engines: BTreeMap<&str, bool> = BTreeMap::new();
        for slot in &plan.slots {
            let has_steps = plan
                .steps
                .iter()
                .any(|step| step.recipe.as_str().split('/').next() == Some(slot.engine.as_str()));
            *engines.entry(slot.engine.as_str()).or_default() |= has_steps;
        }
        for (engine, has_steps) in engines {
            if !has_steps {
                notes.push(Note {
                    code: "no_recipe_for_engine".to_owned(),
                    detail: format!(
                        "This release of the knowledge base carries no recipe for {engine} on \
                         this machine, so the plan lists no step for it and could not be \
                         carried out as it stands."
                    ),
                });
            }
        }
        for download in downloads {
            // What the knowledge base does not say about a download is said to be unknown. It
            // is never read as "no": a download nobody called free of conditions is not shown
            // as free of them (D-F09-40).
            let unsaid: Vec<&str> = [
                (
                    download.requires_acceptance.is_none(),
                    "whether its licence has to be accepted before the download",
                ),
                (
                    download.gated.is_none(),
                    "whether its host hands it only to an account that accepted the publisher's \
                     terms",
                ),
            ]
            .into_iter()
            .filter_map(|(absent, what)| absent.then_some(what))
            .collect();
            if !unsaid.is_empty() {
                notes.push(Note {
                    code: "consent_not_known".to_owned(),
                    detail: format!(
                        "{}: the knowledge base does not say {}. That is not known; it has not \
                         been said that nothing is asked.",
                        download.artifact,
                        unsaid.join(", nor ")
                    ),
                });
            }
            for problem in download.disk.iter().flat_map(|disk| disk.problems.iter()) {
                notes.push(Note {
                    code: serde_json::to_value(problem.code)
                        .ok()
                        .and_then(|code| code.as_str().map(str::to_lowercase))
                        .unwrap_or_default(),
                    detail: format!("{}: {}", download.artifact, problem.detail),
                });
            }
        }
        if !plan.slots.is_empty() {
            notes.push(Note {
                code: "time_not_estimated".to_owned(),
                detail: "The time the plan would take and the restarts it would need are not \
                         estimated yet."
                    .to_owned(),
            });
        }
        notes
    }

    /// The review of a plan.
    pub fn review(&self, plan: Plan, head: ReviewHead) -> Review {
        let downloads = self.downloads(&plan.steps);
        let listed = self.listed();
        let mut notes = Self::notes(&plan, &downloads, &head.brain);
        if let Some(note) = listed
            .actions
            .iter()
            .find_map(|action| match action.body() {
                fire_types::action::ActionBody::Service {
                    op: fire_types::recipe::ServiceOp::Register,
                    spec: Some(spec),
                    ..
                } => speech_port_note(&spec.api),
                _ => None,
            })
        {
            notes.push(note);
        }
        // A declared switch to another variant that the review does not list sends a run that
        // chooses it back here; the review says so before consent (spec F04, D-F04-133).
        notes.extend(listed.unlisted.into_iter().map(|detail| Note {
            code: "alternate_not_listed".to_owned(),
            detail,
        }));
        // A plan of several slots whose release states no residency rule that holds (D-F09-95).
        if self.residency_fallback {
            notes.push(Note {
                code: "residency_policy_missing".to_owned(),
                detail: "This release states no residency rule that holds on this machine, so \
                         text stays loaded and every other slot is loaded when it is asked for."
                    .to_owned(),
            });
        }
        // A plan that holds a model nobody has run says so once, beside every line that shows
        // one (spec F09, D-F09-142).
        if plan
            .slots
            .iter()
            .any(|slot| fire_types::is_untested_model(slot.model.as_str()))
        {
            notes.push(Note {
                code: "NOT_YET_TESTED".to_owned(),
                detail: "This plan holds a model nobody here has run: the file is the one the hub \
                         published at that commit, with that size and digest; that the engine \
                         loads it, its chat template, whether it calls tools, and how good it is \
                         are not known."
                    .to_owned(),
            });
        }
        let slots: Vec<SlotReview> = self
            .slot_order
            .iter()
            .map(|slot| self.slot_review(slot))
            .collect();
        Review {
            outcome: if slots.iter().all(|slot| slot.chosen.is_some()) {
                ReviewOutcome::Planned
            } else {
                ReviewOutcome::PlanIncomplete
            },
            explanation: explanation(plan.intent, &slots),
            run_id: plan.run_id,
            stage: head.stage.as_str().to_owned(),
            intent: plan.intent,
            kb_release: plan.kb_release,
            profile_hash: plan.profile_hash.clone(),
            hardware_class: head.hardware_class,
            brain: head.brain,
            slots,
            downloads,
            steps: plan.steps.clone(),
            grant: self.knowledge.grant(),
            consents: Some(consents_needed(&listed.preview, &plan.alternates)),
            actions: listed.preview,
            totals: plan.totals.clone(),
            notes,
            refused_pick: head.refused_pick,
            devices: self.devices(),
            policy_refusal: None,
            plan,
        }
    }
}

/// Warn before approval when the engine itself accepts unauthenticated speech requests.
/// Every review consumer already displays these notes, including the desktop and CLI.
fn speech_port_note(api: &fire_types::service::ServiceApi) -> Option<Note> {
    use fire_types::service::{Route, UpstreamAuth};

    let speech = api.routes.iter().any(|route| {
        matches!(
            route,
            Route::AudioTranscriptions | Route::AudioTranslations | Route::AudioSpeech
        )
    });
    (speech && api.auth == UpstreamAuth::None).then(|| Note {
        code: "speech_port_without_auth".to_owned(),
        detail: "The speech engine opens a local port without a password. Other accounts, programs and web pages on this computer may reach it directly, even when Fire requires a key. Use speech only on a trusted computer and close untrusted pages while it runs.".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;

    #[test]
    fn speech_port_warning_follows_the_service_routes_and_authentication() {
        use fire_types::service::{AdapterKind, Route, ServiceApi, UpstreamAuth};
        let mut api = ServiceApi {
            adapter: AdapterKind::Passthrough,
            routes: vec![Route::Chat],
            auth: UpstreamAuth::None,
        };
        assert!(super::speech_port_note(&api).is_none());
        for route in [
            Route::AudioTranscriptions,
            Route::AudioTranslations,
            Route::AudioSpeech,
        ] {
            api.routes = vec![Route::Models, route];
            api.auth = UpstreamAuth::None;
            let warning = super::speech_port_note(&api).unwrap();
            assert_eq!(warning.code, "speech_port_without_auth");
            assert!(warning.detail.contains("web pages"));
            api.auth = UpstreamAuth::Bearer;
            assert!(super::speech_port_note(&api).is_none());
        }
    }

    /// D-F05-46: an adopted file is no download; linked it takes no room, copied its bytes once;
    /// a downloaded file is both its bytes.
    #[test]
    fn the_totals_count_no_download_for_an_adoption_and_a_copy_once() {
        let row = |bytes: u64, found: Option<bool>| Download {
            artifact: KbRef::from("artifact.example"),
            bytes,
            what: DownloadFor::Model,
            licence: None,
            hosts: Vec::new(),
            requires_acceptance: None,
            gated: None,
            disk: None,
            consent: Vec::new(),
            restricted: None,
            not_known: Vec::new(),
            found: found.map(|link| fire_types::FoundSource {
                store: KbRef::from("scan.example-models"),
                link,
            }),
        };
        assert_eq!(download_and_disk(&[]), (0, 0));
        assert_eq!(download_and_disk(&[row(100, None)]), (100, 100));
        assert_eq!(download_and_disk(&[row(100, Some(true))]), (0, 0));
        assert_eq!(download_and_disk(&[row(100, Some(false))]), (0, 100));
        assert_eq!(
            download_and_disk(&[row(100, None), row(40, Some(true)), row(7, Some(false))]),
            (100, 107)
        );
    }

    fn preview(n: u32, consent: &[&str]) -> ActionPreview {
        serde_json::from_value(json!({
            "n": n,
            "step": { "recipe": "engine.a/install", "n": n, "kind": "fetch" },
            "kind": "fetch",
            "safety": "S1",
            "consent": consent,
            "undo": "auto",
        }))
        .unwrap()
    }

    /// Spec F09, D-F09-114 (F12's `AR-F09-26`): one entry per flag, in the order the list first
    /// needs it, with every action that needs it; an alternate's own flags are there too, by
    /// the alternate and its own numbers, because an approval covers it.
    #[test]
    fn the_consents_an_approval_needs_are_listed_once_each_with_what_needs_them() {
        let alternate = fire_types::Alternate {
            recipe: KbRef::from("engine.a/install"),
            step: "get".to_owned(),
            alt: "smaller".to_owned(),
            variant: "small".to_owned(),
            actions: vec![
                preview(1, &["metered_network"]),
                preview(2, &["restricted_licence"]),
            ],
            actions_sha256: "0".repeat(64).parse().unwrap(),
        };
        let needs = consents_needed(
            &[
                preview(1, &["metered_network"]),
                preview(2, &[]),
                preview(3, &["large_download", "metered_network"]),
            ],
            std::slice::from_ref(&alternate),
        );
        let document = serde_json::to_value(&needs).unwrap();
        assert_eq!(
            document,
            json!([
                {
                    "flag": "metered_network",
                    "actions": [1, 3],
                    "alternates": [{
                        "recipe": "engine.a/install", "step": "get", "alt": "smaller",
                        "actions": [1]
                    }]
                },
                { "flag": "large_download", "actions": [3] },
                {
                    "flag": "restricted_licence",
                    "actions": [],
                    "alternates": [{
                        "recipe": "engine.a/install", "step": "get", "alt": "smaller",
                        "actions": [2]
                    }]
                }
            ])
        );
        // A list that needs nothing says so with an empty list.
        assert_eq!(
            serde_json::to_value(consents_needed(&[preview(1, &[])], &[])).unwrap(),
            json!([])
        );
    }
}
