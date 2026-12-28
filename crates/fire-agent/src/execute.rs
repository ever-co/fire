// SPDX-License-Identifier: Apache-2.0
//! After the review (spec F09, §10.3): what may run, in which state, and what is published.
//!
//! This module carries nothing out. It holds the run machine's rules for the part of a run
//! that follows `REVIEW` — which state carries which action, what an approval grants, what
//! the plan's list is when it is resolved again, what `active.json` says — as functions over
//! data. Whoever carries a run (the command, in M3) puts them together with the executor,
//! which this crate does not link: there is still no port here for a download, a step or a
//! process (D-F09-4).

use fire_types::action::{Action, ActionBody, Grants};
use fire_types::endpoint::{ActiveConfig, ActiveResidency, ActiveSlot, DeviceBudget};
use fire_types::kb::ConsentFlag;
use fire_types::recipe::ServiceOp;
use fire_types::service::ServiceSpec;
use fire_types::{
    ActionCode, Approval, BuiltinAction, JournalKind, JournalRecord, KbRef, Plan, RunState,
    SafetyClass, ServiceId, StepKind, StepRef, StepResult, Timestamp,
};

use crate::plan::Review;
use crate::ports::{AfterFailure, Knowledge, Retried, Serving};

/// `active.json`: what is configured now, relative to the state root.
pub const ACTIVE_FILE: &str = fire_state::layout::files::ACTIVE;

/// The states that carry actions of a plan's list. One of them that a run leaves with
/// nothing carried in it was passed through, and its journal says `no_recipe` (D-F09-50) —
/// said plainly, and never as a measurement of nought. No release has a recipe of `benchmark`
/// or `tune`: the run's own work fills those two states, and says what it did in each
/// (D-F09-68, D-F09-69).
pub const CARRYING: [RunState; 4] = [
    RunState::Execute,
    RunState::Bench,
    RunState::Tune,
    RunState::Verify,
];

/// The states a run passes through after its review, in order (D-F09-50).
pub const AFTER_REVIEW: [RunState; 7] = [
    RunState::Review,
    RunState::Execute,
    RunState::Bench,
    RunState::Tune,
    RunState::Verify,
    RunState::Publish,
    RunState::Done,
];

/// The state that carries an action out: the one named after its recipe's verb, for a
/// `benchmark`, a `tune` and a `verify`; `EXECUTE` for everything else, the built-in that
/// stores a model included (D-F09-50).
pub fn state_of(action: &Action) -> RunState {
    match action.step().recipe.as_str().rsplit('/').next() {
        Some("benchmark") => RunState::Bench,
        Some("tune") => RunState::Tune,
        Some("verify") => RunState::Verify,
        _ => RunState::Execute,
    }
}

/// Why a plan is not carried out, before its first effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// The action's code, as F04 names it.
    pub code: ActionCode,
    /// What was found, in a sentence.
    pub detail: String,
}

/// The plan's action list, resolved again for the choices the review shows, in the order the
/// plan placed them (D-F09-44). It is the list whose digest the plan records only if the
/// release and the machine are the ones the plan was made on; the caller compares.
pub fn actions(knowledge: &dyn Knowledge, review: &Review) -> Result<Vec<Action>, Refused> {
    actions_with(knowledge, review, &Retried::new())
}

/// The same list with the values declared retries gave (D-F09-67): the approved list where no
/// retry changed anything.
pub fn actions_with(
    knowledge: &dyn Knowledge,
    review: &Review,
    retried: &Retried,
) -> Result<Vec<Action>, Refused> {
    Ok(slots_with(knowledge, review, retried)?
        .into_iter()
        .flat_map(|(_, actions)| actions)
        .collect())
}

/// Each slot's serving and its actions, in the order the plan placed them.
fn slots_with(
    knowledge: &dyn Knowledge,
    review: &Review,
    retried: &Retried,
) -> Result<Vec<(Serving, Vec<Action>)>, Refused> {
    let mut slots: Vec<(Serving, Vec<Action>)> = Vec::new();
    let mut engines: Vec<KbRef> = Vec::new();
    for slot in &review.slots {
        let listed: usize = slots.iter().map(|(_, actions)| actions.len()).sum();
        let Some(chosen) = &slot.chosen else {
            return Err(Refused {
                code: ActionCode::VariantNone,
                detail: format!("the plan leaves the {} slot undecided", slot.slot),
            });
        };
        let mut serving = Serving::of(&slot.slot, &chosen.ranked);
        serving.with_engine = !engines.contains(&serving.engine);
        serving.first = u32::try_from(listed).unwrap_or(u32::MAX).saturating_add(1);
        serving.retried.clone_from(retried);
        engines.push(serving.engine.clone());
        let found = knowledge.steps(&serving);
        if let Some(blocker) = found.blockers.first() {
            let code = blocker.detail.split(':').next().unwrap_or_default();
            return Err(Refused {
                code: serde_json::from_value(serde_json::Value::from(code))
                    .unwrap_or(ActionCode::RecipeInvalid),
                detail: format!("{}: {}", blocker.recipe, blocker.detail),
            });
        }
        slots.push((serving, found.actions));
    }
    Ok(slots)
}

// ── after a failure (D-F09-67) ───────────────────────────────────────────────

/// The code of the journal's note that says what followed a failure.
pub const ALTERNATIVE: &str = "alternative";

/// What may follow the failure of action `n`, for the slot whose list holds it. `None`: the
/// action is no step of a recipe, and stopping is all that can follow.
pub fn after_failure(
    knowledge: &dyn Knowledge,
    review: &Review,
    retried: &Retried,
    failed: &Action,
    attempts: u32,
) -> Option<AfterFailure> {
    let (serving, _) = slots_with(knowledge, review, retried)
        .ok()?
        .into_iter()
        .find(|(_, actions)| actions.iter().any(|action| action.n() == failed.n()))?;
    knowledge.after_failure(&serving, failed.step(), attempts)
}

/// Who decided what followed a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DecidedBy {
    /// Nobody did: the recipe's first eligible alternative, or stopping when none is.
    Default,
    /// The brain, with an answer Fire validated against what was offered.
    Brain,
}

/// What follows a failure.
#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    /// The declared alternative that was chosen. `None`: the run stops.
    pub alt: Option<fire_types::recipe::Alternative>,
    /// Who chose it.
    pub by: DecidedBy,
    /// Why a brain's answer was not taken, as the code of the check that refused it.
    pub refused: Option<String>,
}

/// The default, or the brain's choice **out of the set that was offered** (D-F04-29). The
/// brain is asked only when the release has a template for the state that executes and
/// something is eligible. Its answer is validated by Fire against this call's identifiers,
/// whatever the brain did; one that names anything else, that cannot be had, or that puts the
/// question to a person nobody is there to be is the default.
pub fn choose(
    brain: &dyn fire_brain::Brain,
    knowledge: &dyn Knowledge,
    alternatives: &fire_types::action::Alternatives,
) -> Decision {
    use fire_brain::action::{Action as Said, Alternative as Picked};
    let default = Decision {
        alt: match &alternatives.default {
            fire_types::action::DefaultAlternative::Declared(id) => alternatives
                .eligible
                .iter()
                .find(|alternative| &alternative.alt == id)
                .cloned(),
            fire_types::action::DefaultAlternative::Abort => None,
        },
        by: DecidedBy::Default,
        refused: None,
    };
    // The brain of kind `none` is the knowledge base's defaults: it decides nothing here.
    if alternatives.eligible.is_empty() || brain.info().kind == fire_brain::brain::BrainKind::None {
        return default;
    }
    let Ok(template) = knowledge.prompt(RunState::Execute) else {
        return default;
    };
    let schema = fire_brain::ActionSchema::build(
        RunState::Execute,
        fire_brain::Enumerations::new().with_alternatives(
            &alternatives.step,
            alternatives
                .eligible
                .iter()
                .map(|alternative| alternative.alt.clone()),
        ),
    );
    let call = fire_brain::BrainCall::new(
        RunState::Execute,
        fire_brain::PromptRef::new(template.id),
        schema.clone(),
    );
    let answer = match fire_brain::block_on(brain.decide(call)) {
        Ok(output) => fire_brain::Validator::new(&schema)
            .validate(&output.action.to_json())
            .map_err(|invalid| invalid.code().as_str().to_owned()),
        Err(fire_brain::BrainError::Invalid(invalid)) => Err(invalid.code().as_str().to_owned()),
        Err(other) => Err(other.code().to_owned()),
    };
    match answer {
        Ok(Said::ChooseAlternative {
            alt: Picked::Declared(id),
            ..
        }) => Decision {
            alt: alternatives
                .eligible
                .iter()
                .find(|alternative| alternative.alt == id.as_str())
                .cloned(),
            by: DecidedBy::Brain,
            refused: None,
        },
        Ok(Said::ChooseAlternative {
            alt: Picked::Abort, ..
        }) => Decision {
            alt: None,
            by: DecidedBy::Brain,
            refused: None,
        },
        // Nobody is there to be asked: the default stands.
        Ok(_) => default,
        Err(code) => Decision {
            refused: Some(code),
            ..default
        },
    }
}

/// The values declared retries gave, read from a run's journal: every note of a retry that
/// changed a parameter, in order, the later standing over the earlier.
pub fn retried(journal: &[JournalRecord]) -> Retried {
    let mut retried = Retried::new();
    for line in journal.iter().filter(|line| is_alternative(line)) {
        let said = |name: &str| line.outputs.get(name);
        let (Some(recipe), Some(param), Some(after)) = (
            said("recipe").and_then(serde_json::Value::as_str),
            said("param").and_then(serde_json::Value::as_str),
            said("after"),
        ) else {
            continue;
        };
        let Ok(after) = serde_json::from_value::<fire_types::action::ParamValue>(after.clone())
        else {
            continue;
        };
        retried
            .entry(KbRef::from(recipe))
            .or_default()
            .insert(param.to_owned(), after);
    }
    retried
}

/// How many times the action `n` was retried in this run.
pub fn retries_of(journal: &[JournalRecord], n: u32) -> u32 {
    let count = journal
        .iter()
        .filter(|line| is_alternative(line))
        .filter(|line| {
            line.outputs
                .get("action")
                .and_then(serde_json::Value::as_u64)
                == Some(u64::from(n))
                && line.outputs.get("do").and_then(serde_json::Value::as_str) == Some("retry")
        })
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn is_alternative(line: &JournalRecord) -> bool {
    line.kind == JournalKind::Note
        && line.outputs.get("code").and_then(serde_json::Value::as_str) == Some(ALTERNATIVE)
}

/// Whether a list with retried values may be carried out (D-F09-67): the approved list,
/// resolved again without them, is the one the plan's digest names — the caller has compared
/// that — and the list resolved with them differs from it **only** in actions of the recipes
/// whose parameters a declared retry changed. Anything else is `ACTIONS_CHANGED`. The answer
/// is the numbers of the actions that differ.
pub fn amended(
    approved: &[Action],
    amended: &[Action],
    retried: &Retried,
) -> Result<Vec<u32>, Refused> {
    amended_with(approved, amended, retried, &[])
}

/// [`amended`], where the actions numbered in `placed` may differ too: the actions of a slot
/// the run placed again to fit what was free, within the band its review showed (spec F09,
/// D-F09-164). Nothing else may.
pub fn amended_with(
    approved: &[Action],
    amended: &[Action],
    retried: &Retried,
    placed: &[u32],
) -> Result<Vec<u32>, Refused> {
    let changed = || Refused {
        code: ActionCode::ActionsChanged,
        detail: "the list with the retried values is not the approved list with those values \
                 changed"
            .to_owned(),
    };
    if approved.len() != amended.len() {
        return Err(changed());
    }
    let mut differ = Vec::new();
    for (before, after) in approved.iter().zip(amended) {
        if before.n() != after.n() || before.step().recipe != after.step().recipe {
            return Err(changed());
        }
        if fire_recipe::canonical(std::slice::from_ref(before))
            != fire_recipe::canonical(std::slice::from_ref(after))
        {
            let by_retry = retried.contains_key(&before.step().recipe);
            // A placement brings no new download, no change of the system and no action of
            // another class or consent (D-F09-164): what it changes is how an engine is started.
            let by_placement = placed.contains(&before.n())
                && before.safety() == after.safety()
                && before.consent() == after.consent()
                && !brings_or_changes(before)
                && !brings_or_changes(after);
            if !by_retry && !by_placement {
                return Err(changed());
            }
            differ.push(before.n());
        }
    }
    Ok(differ)
}

/// Whether an action brings something onto the machine or changes the system: what a placement
/// may never change (D-F09-164).
const fn brings_or_changes(action: &Action) -> bool {
    matches!(
        action.body(),
        ActionBody::Fetch { .. }
            | ActionBody::StoreModel { .. }
            | ActionBody::Unpack { .. }
            | ActionBody::PullImage { .. }
            | ActionBody::Pkg { .. }
            | ActionBody::Installer { .. }
            | ActionBody::OsSetting { .. }
            | ActionBody::Reboot { .. }
            | ActionBody::Firewall { .. }
    )
}

/// The numbers of each slot's own actions in the list, by slot, in the plan's order: the
/// engine's recipes where the slot is the first to list them, its model and its slot's recipes
/// (D-F09-44).
pub fn slot_actions(
    knowledge: &dyn Knowledge,
    review: &Review,
    retried: &Retried,
) -> Result<Vec<(String, Vec<u32>)>, Refused> {
    Ok(slots_with(knowledge, review, retried)?
        .into_iter()
        .map(|(serving, actions)| (serving.slot, actions.iter().map(Action::n).collect()))
        .collect())
}

// ── switching to another variant (spec F04, D-F04-133) ────────────────────────

/// What the note of a switch to another variant says (D-F04-133): it is the note of the
/// alternative that followed the failure, with the variant switched from and to, and the number
/// the alternate's first action is given.
pub const SWITCHED_TO: &str = "switched_to";

/// One switch a run made to another variant of a recipe, as its journal records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switched {
    /// The recipe.
    pub recipe: KbRef,
    /// The step whose failure it followed.
    pub step: String,
    /// The declared alternative.
    pub alt: String,
    /// The variant that failed.
    pub from: String,
    /// The variant switched to.
    pub to: String,
    /// The number the alternate's first action is given.
    pub first: u32,
}

/// Every switch a run made, in the order it made them: every note of an alternative that says
/// `switched_to`.
pub fn switched(journal: &[JournalRecord]) -> Vec<Switched> {
    journal
        .iter()
        .filter(|line| is_alternative(line))
        .filter_map(|line| {
            let text = |name: &str| line.outputs.get(name).and_then(serde_json::Value::as_str);
            Some(Switched {
                recipe: KbRef::from(text("recipe")?),
                step: text("step")?.to_owned(),
                alt: text("alt")?.to_owned(),
                from: text("from")?.to_owned(),
                to: text(SWITCHED_TO)?.to_owned(),
                first: u32::try_from(line.outputs.get("first")?.as_u64()?).ok()?,
            })
        })
        .collect()
}

/// The number the first action of the plan's alternate `k` is given when a run switches to it
/// (D-F04-133): after the approved list's last, and after every alternate the plan lists before
/// it, so no two lines of a run ever share a number however many switches it makes.
pub fn switch_first(approved: &[Action], alternates: &[fire_types::Alternate], k: usize) -> u32 {
    let last = approved.iter().map(Action::n).max().unwrap_or(0);
    let before: usize = alternates
        .iter()
        .take(k)
        .map(|alternate| alternate.actions.len())
        .sum();
    last.saturating_add(u32::try_from(before).unwrap_or(u32::MAX))
        .saturating_add(1)
}

/// The actions of the plan's alternate, resolved again as the plan resolved them — the same
/// recipe, the same values, the variant it names — numbered from `first` (D-F04-133). The list
/// numbered from 1 must be the one the review listed: its digest is compared, and anything else
/// is `ACTIONS_CHANGED`.
pub fn alternate_actions(
    knowledge: &dyn Knowledge,
    review: &Review,
    alternate: &fire_types::Alternate,
    first: u32,
) -> Result<Vec<Action>, Refused> {
    let changed = |detail: &str| Refused {
        code: ActionCode::ActionsChanged,
        detail: format!(
            "the actions of the variant `{}` of {} are not the ones the review listed: {detail}",
            alternate.variant, alternate.recipe
        ),
    };
    let (serving, _) = slots_with(knowledge, review, &Retried::new())?
        .into_iter()
        .find(|(_, actions)| {
            actions
                .iter()
                .any(|action| action.step().recipe == alternate.recipe)
        })
        .ok_or_else(|| changed("no slot of the plan runs that recipe"))?;
    let at = |first: u32| {
        knowledge
            .switched(
                &serving,
                &alternate.recipe,
                (&alternate.step, &alternate.alt),
                first,
            )
            .ok_or_else(|| changed("it is not resolved again here"))
    };
    if fire_recipe::digest(&at(1)?) != alternate.actions_sha256 {
        return Err(changed("its digest differs"));
    }
    at(first)
}

/// The list a pass carries once the run switched (D-F04-133): for each switch, in the order it
/// was made, the actions of its recipe taken out of `list` and the alternate's put where the
/// first of them stood, numbered as the switch numbered them. An alternate the plan does not
/// list, or whose actions are not the ones the review listed, is `ACTIONS_CHANGED`.
pub fn with_switches(
    knowledge: &dyn Knowledge,
    review: &Review,
    plan: &Plan,
    mut list: Vec<Action>,
    switched: &[Switched],
) -> Result<Vec<Action>, Refused> {
    for switch in switched {
        let alternate = plan
            .alternates
            .iter()
            .find(|alternate| {
                alternate.recipe == switch.recipe
                    && alternate.step == switch.step
                    && alternate.alt == switch.alt
            })
            .ok_or_else(|| Refused {
                code: ActionCode::ActionsChanged,
                detail: format!(
                    "the run switched {} to the alternative `{}`, which the plan does not list",
                    switch.recipe, switch.alt
                ),
            })?;
        let actions = alternate_actions(knowledge, review, alternate, switch.first)?;
        let at = list
            .iter()
            .position(|action| action.step().recipe == switch.recipe)
            .unwrap_or(list.len());
        list.retain(|action| action.step().recipe != switch.recipe);
        list.splice(at..at, actions);
    }
    Ok(list)
}

/// The consent flags a list needs, each once, in the order the list first needs them.
pub fn consent_needed(actions: &[Action]) -> Vec<ConsentFlag> {
    let mut needed = Vec::new();
    for flag in actions.iter().flat_map(Action::consent) {
        if !needed.contains(flag) {
            needed.push(*flag);
        }
    }
    needed
}

/// What an approval grants for a list (D-F09-51, D-F09-76): the approval itself, the consent
/// that was given, and the class the person allowed — or why nothing may run. `granted` is that
/// class: what the approval records, or more when a flag given now grants more. A list whose
/// highest class is above it is refused before its first effect, with the flag that grants it.
pub fn grants(
    actions: &[Action],
    approval: Option<&Approval>,
    consent: &[ConsentFlag],
    granted: SafetyClass,
) -> Result<Grants, Refused> {
    let Some(approval) = approval else {
        return Err(Refused {
            code: ActionCode::ConsentMissing,
            detail: "the plan is not approved".to_owned(),
        });
    };
    if let Some(flag) = consent_needed(actions)
        .into_iter()
        .find(|flag| !consent.contains(flag))
    {
        return Err(Refused {
            code: ActionCode::ConsentMissing,
            detail: format!(
                "the plan needs the consent `{}`, which was not given",
                flag.as_str()
            ),
        });
    }
    let highest = actions
        .iter()
        .map(Action::safety)
        .max()
        .unwrap_or(SafetyClass::S0);
    if highest > granted {
        return Err(Refused {
            code: ActionCode::ClassNotAllowed,
            detail: format!(
                "the plan holds an action of class {} ({}), and {} was granted: `--max-class {}` \
                 grants it",
                highest.as_str(),
                class_meaning(highest),
                granted.as_str(),
                highest.as_str()
            ),
        });
    }
    Ok(Grants {
        approval: Some(approval.clone()),
        consent: consent.to_vec(),
        max_class: granted.max(SafetyClass::S2),
    })
}

/// What a class above S2 lets an action do, in a few words.
const fn class_meaning(class: SafetyClass) -> &'static str {
    match class {
        SafetyClass::S4 => "a restart of the computer",
        SafetyClass::S3 => "a change for every user of the computer, which needs an administrator",
        _ => "a change Fire makes as you",
    }
}

/// Each recipe of the plan's list with the values its parameters were resolved to, by the
/// recipe's id (D-F09-77): what the helper resolves an elevated action from again. The same
/// selection and resolution that made the list, retried values included.
pub fn bindings(
    knowledge: &dyn Knowledge,
    review: &Review,
    retried: &Retried,
) -> std::collections::BTreeMap<KbRef, Vec<fire_types::action::Binding>> {
    let mut all = std::collections::BTreeMap::new();
    let mut engines: Vec<KbRef> = Vec::new();
    let mut listed: u32 = 0;
    for slot in &review.slots {
        let Some(chosen) = &slot.chosen else {
            continue;
        };
        let mut serving = Serving::of(&slot.slot, &chosen.ranked);
        serving.with_engine = !engines.contains(&serving.engine);
        serving.first = listed.saturating_add(1);
        serving.retried.clone_from(retried);
        engines.push(serving.engine.clone());
        let found = knowledge.steps(&serving);
        listed = listed.saturating_add(u32::try_from(found.actions.len()).unwrap_or(u32::MAX));
        all.extend(found.bindings);
    }
    all
}

/// The step a run's own effect at `PUBLISH` is written down as: the built-in that writes
/// `active.json`.
pub fn publish_step() -> StepRef {
    builtin_step(BuiltinAction::PublishActive)
}

/// The step a run's own effect in `BENCH` is written down as: the built-in that writes
/// `machine/calibration.json` (spec F06, D-F06-40).
pub fn calibrate_step() -> StepRef {
    builtin_step(BuiltinAction::CalibrateMachine)
}

/// The step a run's own effect in `TUNE` is written down as: the built-in that replaces an
/// instance's record with the configuration kept (spec F06, D-F06-41).
pub fn tune_keep_step() -> StepRef {
    builtin_step(BuiltinAction::TuneKeep)
}

/// The step a run's own effect in `TUNE` is written down as when it remembers what a tuning
/// kept: the built-in that writes `machine/tuned.json` (spec F06, D-F06-110).
pub fn tune_remember_step() -> StepRef {
    builtin_step(BuiltinAction::TuneRemember)
}

fn builtin_step(builtin: BuiltinAction) -> StepRef {
    StepRef {
        recipe: KbRef::from(builtin.as_str()),
        variant: None,
        n: 1,
        kind: StepKind::WriteFile,
        id: None,
        phase: None,
    }
}

// ── BENCH and TUNE (D-F09-69) ────────────────────────────────────────────────

/// The code of the note that says what a benchmark's record changed of the calibration.
pub const CALIBRATION: &str = "calibration";
/// The code of the note that a tuning begins: what it varies, in what box, from what base.
pub const TUNING: &str = "tuning";
/// The code of the note of one configuration a tuning tried, and what came of it.
pub const TUNING_TRIAL: &str = "tuning_trial";
/// The code of the note that a tuning ended: how, what was kept, and the configuration the
/// engine was left in.
pub const TUNING_END: &str = "tuning_end";
/// The code of the note that no tuning was made, and why.
pub const TUNING_NOT_RUN: &str = "tuning_not_run";

/// What a tuning of the slot `slot` can vary, read with the values declared retries gave
/// (spec F06, D-F06-41). `None`: the plan has no such slot, or leaves it undecided.
pub fn tuning_space(
    knowledge: &dyn Knowledge,
    review: &Review,
    retried: &Retried,
    slot: &str,
) -> Option<crate::ports::TuningSpace> {
    let chosen = review
        .slots
        .iter()
        .find(|held| held.slot == slot)?
        .chosen
        .as_ref()?;
    let mut serving = Serving::of(slot, &chosen.ranked);
    serving.retried.clone_from(retried);
    Some(knowledge.tuning_of(
        &serving,
        &crate::ports::Chosen::of(&chosen.ranked, review.intent),
    ))
}

/// The specification the slot's instance is registered with when the parameters `knobs` of
/// `recipe` have the values given (spec F06, D-F06-41): the plan's list resolved again with
/// them as declared retries are (D-F09-67), and its `register` for the slot. A value the
/// recipe would refuse is refused here the same way.
pub fn configured(
    knowledge: &dyn Knowledge,
    review: &Review,
    retried: &Retried,
    slot: &str,
    recipe: &KbRef,
    knobs: &std::collections::BTreeMap<String, fire_types::action::ParamValue>,
) -> Result<ServiceSpec, Refused> {
    let mut with = retried.clone();
    with.entry(recipe.clone()).or_default().extend(
        knobs
            .iter()
            .map(|(name, value)| (name.clone(), value.clone())),
    );
    actions_with(knowledge, review, &with)?
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Service {
                op: ServiceOp::Register,
                slot: registered,
                spec: Some(spec),
                ..
            } if registered == slot => Some(spec.as_ref().clone()),
            _ => None,
        })
        .ok_or_else(|| Refused {
            code: ActionCode::ParamUnresolved,
            detail: format!("no action of the plan registers an instance for the {slot} slot"),
        })
}

/// The configuration each instance was left in by the run's tuning, read from the run's own
/// journal: the knobs of its last `tuning_end` note. An instance no tuning ended for is not
/// named.
pub fn tuned(
    journal: &[JournalRecord],
) -> std::collections::BTreeMap<ServiceId, fire_types::tuning::Configuration> {
    let mut found = std::collections::BTreeMap::new();
    for line in journal.iter().filter(|line| {
        line.kind == JournalKind::Note
            && line.outputs.get("code").and_then(serde_json::Value::as_str) == Some(TUNING_END)
    }) {
        let service = line
            .outputs
            .get("service_id")
            .and_then(serde_json::Value::as_str)
            .and_then(|id| id.parse::<ServiceId>().ok());
        let knobs = line
            .outputs
            .get("knobs")
            .and_then(serde_json::Value::as_object);
        if let (Some(service), Some(knobs)) = (service, knobs) {
            found.insert(
                service,
                knobs
                    .iter()
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect(),
            );
        }
    }
    found
}

/// An instance a run registered: its id, and what it was registered as.
#[derive(Debug, Clone, Copy)]
pub struct Instance<'a> {
    /// The instance.
    pub service_id: ServiceId,
    /// What it was registered as: the very document its record holds, because a record is
    /// written once from the specification the `register` action carried.
    pub spec: &'a ServiceSpec,
}

/// The instances a run registered, read from its own journal: for every `register` of the
/// list, the instance its last good `result` line names. An action with no such line
/// registered nothing.
pub fn instances<'a>(actions: &'a [Action], journal: &[JournalRecord]) -> Vec<Instance<'a>> {
    actions
        .iter()
        .filter_map(|action| {
            let ActionBody::Service {
                op: ServiceOp::Register,
                spec: Some(spec),
                ..
            } = action.body()
            else {
                return None;
            };
            let said = |line: &JournalRecord, name: &str| line.outputs.get(name).cloned();
            let line = journal.iter().rev().find(|line| {
                line.kind == JournalKind::Result
                    && line.result == Some(StepResult::Ok)
                    && said(line, "action").and_then(|n| n.as_u64()) == Some(u64::from(action.n()))
            })?;
            let service_id = said(line, "service_id")?.as_str()?.parse().ok()?;
            Some(Instance { service_id, spec })
        })
        .collect()
}

/// `active.json` for a run that published (D-F09-55): one entry per slot of the plan that
/// has an instance. The context and the sequences are the ones the engine was **started
/// with**, read from what the instance was registered as and not from the plan.
///
/// A slot is published as resident unless the plan says it is loaded on demand (D-F09-64). A
/// plan of several slots also publishes its residency's idle time and, in `devices`, what the
/// residency manager may hold on each device (D-F09-100; F11, D-F11-52): what
/// [`device_budgets`] reads off the review. A plan of one slot publishes neither, as before.
///
/// `tuned` names, per instance, the configuration a tuning left it in (spec F06, D-F06-41):
/// the slot says it, and an instance it does not name says nothing of knobs. Whoever passes
/// `instances` passes the specification the instance's record holds — the one a tuning kept,
/// where one did — so that what is published is what is started.
pub fn active_config(
    plan: &Plan,
    at: Timestamp,
    instances: &[Instance<'_>],
    tuned: &std::collections::BTreeMap<ServiceId, fire_types::tuning::Configuration>,
    devices: Vec<DeviceBudget>,
) -> ActiveConfig {
    let slots = plan
        .slots
        .iter()
        .filter_map(|slot| {
            let instance = instances
                .iter()
                .find(|instance| instance.spec.slot == slot.slot)?;
            Some(ActiveSlot {
                slot: slot.slot.clone(),
                engine: slot.engine.clone(),
                model: slot.model.clone(),
                artifact: slot.artifact.clone(),
                service_id: instance.service_id,
                context: instance.spec.serve.context,
                sequences: instance.spec.serve.sequences,
                resident: !plan.residency.on_demand.contains(&slot.slot),
                knobs: tuned.get(&instance.service_id).cloned().unwrap_or_default(),
            })
        })
        .collect();
    ActiveConfig {
        schema_version: fire_types::SCHEMA_VERSION,
        machine_id: plan.machine_id,
        run_id: plan.run_id,
        kb_release: plan.kb_release,
        at,
        slots,
        // A plan of one slot states no residency, and none is published (D-F09-100).
        residency: (plan.residency != fire_types::Residency::default()).then_some(
            ActiveResidency {
                idle_unload_s: plan.residency.idle_unload_s,
            },
        ),
        devices,
    }
}

/// What `active.json`'s `devices` says for a plan (D-F09-100): for each device the plan used,
/// its usable memory less its headroom, as the rankings planned against it — the review's
/// [`crate::plan::DeviceShare`]s. Empty for a plan of one slot.
pub fn device_budgets(review: &crate::plan::Review) -> Vec<DeviceBudget> {
    review
        .devices
        .iter()
        .map(|device| DeviceBudget {
            device: device.device.clone(),
            budget_bytes: device.budget_bytes,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use fire_types::action::{Alternatives, DefaultAlternative};
    use fire_types::recipe::{AltDo, Alternative};
    use fire_types::{JournalKind, JournalRecord, RunId, RunState};
    use serde_json::json;

    use super::{DecidedBy, choose, retried, retries_of};
    use crate::testing::{FixedKnowledge, Script, ScriptedBrain};

    fn declared(id: &str, action: AltDo) -> Alternative {
        Alternative {
            alt: id.to_owned(),
            action,
            to: None,
            when: None,
            with: None,
        }
    }

    fn offered() -> Alternatives {
        Alternatives {
            step: "start".to_owned(),
            eligible: vec![
                declared("fewer-threads", AltDo::Retry),
                declared("go-on", AltDo::Skip),
            ],
            default: DefaultAlternative::Declared("fewer-threads".to_owned()),
        }
    }

    fn answering(alt: &str) -> ScriptedBrain {
        ScriptedBrain::model([Script::Answer(
            json!({ "action": "choose_alternative", "step": "start", "alt": alt }),
        )])
    }

    #[test]
    fn a_brain_chooses_among_what_was_offered_and_nothing_else() {
        let knowledge = FixedKnowledge::new();
        let chose = |brain: &ScriptedBrain| choose(brain, &knowledge, &offered());

        // One that was offered is taken, and said to be the brain's.
        let picked = chose(&answering("go-on"));
        assert_eq!(picked.by, DecidedBy::Brain);
        assert_eq!(picked.alt.unwrap().alt, "go-on");

        // One that was not offered is refused by Fire's validation: the default stands, and
        // why the answer was not taken is kept.
        let invented = chose(&answering("everything-at-once"));
        assert_eq!(invented.by, DecidedBy::Default);
        assert_eq!(invented.alt.unwrap().alt, "fewer-threads");
        assert!(invented.refused.is_some());

        // Stopping is the brain's to choose too.
        let stop = chose(&answering("abort"));
        assert_eq!((stop.by, stop.alt), (DecidedBy::Brain, None));

        // A brain that cannot be had is the default, with its code.
        let silent = chose(&ScriptedBrain::model([]));
        assert_eq!(silent.by, DecidedBy::Default);
        assert!(silent.refused.is_some());
    }

    #[test]
    fn with_nothing_to_choose_from_or_no_template_nobody_is_asked() {
        // A brain with no script would answer that it ran out: not being asked, it says
        // nothing, and the decision carries no refusal.
        let mut knowledge = FixedKnowledge::new();
        let nothing = Alternatives {
            step: "start".to_owned(),
            eligible: Vec::new(),
            default: DefaultAlternative::Abort,
        };
        let stop = choose(&ScriptedBrain::model([]), &knowledge, &nothing);
        assert_eq!(
            (stop.alt, stop.by, stop.refused),
            (None, DecidedBy::Default, None)
        );

        knowledge.template = None;
        let first = choose(&ScriptedBrain::model([]), &knowledge, &offered());
        assert_eq!(first.alt.unwrap().alt, "fewer-threads");
        assert_eq!((first.by, first.refused), (DecidedBy::Default, None));
    }

    #[test]
    fn the_journal_says_what_was_retried_with_which_value_and_how_often() {
        let run = RunId::generate();
        let note = |outputs: serde_json::Value| {
            let mut line = JournalRecord::new(run, RunState::Execute, JournalKind::Note);
            line.outputs = outputs.as_object().unwrap().clone();
            line
        };
        let value = |number: i64| json!({ "kind": "int", "value": number });
        let journal = vec![
            note(
                json!({ "code": "alternative", "action": 7, "do": "retry", "recipe": "engine.example/serve",
                         "param": "threads", "before": value(8), "after": value(4) }),
            ),
            note(json!({ "code": "alternative", "action": 7, "do": "retry" })),
            note(
                json!({ "code": "alternative", "action": 7, "do": "retry", "recipe": "engine.example/serve",
                         "param": "threads", "before": value(4), "after": value(2) }),
            ),
            note(json!({ "code": "alternative", "action": 9, "do": "skip" })),
            note(json!({ "code": "no_recipe" })),
        ];
        assert_eq!(retries_of(&journal, 7), 3);
        assert_eq!(retries_of(&journal, 9), 0);
        let values = retried(&journal);
        let of_serve = &values[&fire_types::KbRef::from("engine.example/serve")];
        // The later value stands over the earlier one.
        assert_eq!(
            serde_json::to_value(&of_serve["threads"]).unwrap(),
            value(2)
        );
        assert_eq!(values.len(), 1);
    }
}
