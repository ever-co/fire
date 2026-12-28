// SPDX-License-Identifier: Apache-2.0
//! What a model may use on each device (spec F06, D-F06-5 to D-F06-7, D-F06-13).
//!
//! Nothing here decides how much memory a model may have. The class rules decide the budget of
//! the best device, the thresholds policy decides the margin kept free on it, and this module
//! reads both and says which is missing when one is.
//!
//! One thing is structure and is therefore here: *which* of the policy's margins belongs to
//! *which* place a model can sit. How much each keeps is a number, and it is in the release.

use fire_kb::{Facts, ProfileSummary, summarise, summarise_on};
use fire_types::kb::{ClassRules, FactPath, MemoryPool, MemoryValue, ThresholdsPolicy};
use fire_types::service::MemoryFloor;
use fire_types::{MemoryClaim, RAM_DEVICE, Reason, ReasonCode};

use crate::facts::number;

/// The bytes in a gibibyte, the unit the thresholds policy states its headroom in.
const BYTES_PER_GIB: f64 = 1_073_741_824.0;

/// The probe's names for the memory a card has of its own. A usable-memory rule that read one of
/// these produced a budget of card memory; any other fact is main memory, or a share of it.
const CARD_MEMORY_FIELDS: [&str; 2] = ["vram_total_bytes", "vram_free_bytes"];

/// The fact that lists the machine's cards by id.
const CARD_IDS: &str = "gpus[all].id";

/// The probe's figure for main memory that is free right now.
const AVAILABLE_MEMORY: &str = "memory.available_bytes";

/// What a model may use on one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceBudget {
    /// The device: a card's stable id, or [`RAM_DEVICE`].
    pub device: String,
    /// The kind of memory it is.
    pub pool: MemoryPool,
    /// What a model may use here, before the margin.
    pub budget_bytes: u64,
    /// The margin the thresholds policy keeps free here.
    pub headroom_bytes: u64,
    /// What other slots of the same plan already hold here (spec F06, D-F06-69). Nought: nothing
    /// is reserved, as for every ranking of one slot.
    pub reserved_bytes: u64,
    /// What has to stay available here when the engine is started (spec F06, D-F06-113). `None`
    /// unless the device shares the system's memory and its budget came from what was available.
    pub floor: Option<MemoryFloor>,
}

impl DeviceBudget {
    /// What is left to plan with: the budget less the margin, less what other slots hold.
    pub const fn available_bytes(&self) -> u64 {
        self.budget_bytes
            .saturating_sub(self.headroom_bytes)
            .saturating_sub(self.reserved_bytes)
    }

    /// The budget less the margin, before anything was reserved: what the device offers a plan
    /// of several slots as a whole (spec F09, D-F09-100).
    pub const fn usable_bytes(&self) -> u64 {
        self.budget_bytes.saturating_sub(self.headroom_bytes)
    }
}

/// The budgets of one machine under one release.
#[derive(Debug, Clone, PartialEq)]
pub struct Budgets {
    /// What the class rules derived for the machine.
    pub summary: ProfileSummary,
    /// The best device's budget, or why there is none.
    pub best: Result<DeviceBudget, Reason>,
    /// Main memory beside a card, for a placement that keeps part of the model there. `None`
    /// when the best device is not a card with memory of its own, so no such placement exists.
    pub beside: Option<Result<DeviceBudget, Reason>>,
}

/// Reads the budgets out of the class rules, the machine's facts and the thresholds policy.
///
/// * The best device and what a model may use on it are the class rules' answers
///   (`summary.best_device_id`, `summary.usable_model_memory_bytes`).
/// * Which kind of memory that is comes from the fact the winning usable-memory rule read.
/// * The margin is the thresholds policy's `headroom`, which states one for each place a model
///   can sit. On the processor's path that is the processor's own key, so that the share the
///   class rule already kept for the desktop is not kept a second time.
/// * Beside a card, main memory is what the probe reports as available, less its own margin.
pub fn budgets(
    rules: &ClassRules,
    profile: &dyn Facts,
    thresholds: Option<&ThresholdsPolicy>,
) -> Budgets {
    budgets_on(rules, profile, thresholds, None)
}

/// [`budgets`], on the device a person pinned the plan to instead of the class rules' best one
/// (spec F09, D-F09-110). A device the rules refuse gives no budget, with the refusal as the
/// reason: no other device is used in its place.
pub fn budgets_on(
    rules: &ClassRules,
    profile: &dyn Facts,
    thresholds: Option<&ThresholdsPolicy>,
    device: Option<&str>,
) -> Budgets {
    let summary = match device {
        None => summarise(rules, profile),
        Some(device) => {
            summarise_on(rules, profile, device).unwrap_or_else(|refused| refused.summary(rules))
        }
    };
    let best = best_device(rules, &summary, profile, thresholds);
    let beside = match &best {
        Ok(budget) if budget.pool == MemoryPool::Vram => Some(main_memory(profile, thresholds)),
        _ => None,
    };
    Budgets {
        summary,
        best,
        beside,
    }
}

impl Budgets {
    /// The same budgets, each device's reduced by what the claims of other slots hold there
    /// (spec F06, D-F06-69). A claim on a device the plan cannot use here changes nothing. The
    /// headroom is not touched: it is kept once per device, however many slots share it.
    #[must_use]
    pub fn reserving(mut self, claims: &[MemoryClaim]) -> Self {
        let on = |device: &str| {
            claims
                .iter()
                .flat_map(|claim| claim.0.iter())
                .filter(|held| held.device == device)
                .map(|held| held.bytes)
                .fold(0_u64, u64::saturating_add)
        };
        if let Ok(best) = &mut self.best {
            best.reserved_bytes = on(&best.device);
        }
        if let Some(Ok(beside)) = &mut self.beside {
            beside.reserved_bytes = on(&beside.device);
        }
        self
    }
}

fn best_device(
    rules: &ClassRules,
    summary: &ProfileSummary,
    profile: &dyn Facts,
    thresholds: Option<&ThresholdsPolicy>,
) -> Result<DeviceBudget, Reason> {
    let (Some(device), Some(budget_bytes)) = (
        summary.best_device_id.as_deref(),
        summary.usable_model_memory_bytes,
    ) else {
        let why: Vec<&str> = summary
            .warnings
            .iter()
            .map(|warning| warning.detail.as_str())
            .collect();
        return Err(Reason::new(
            ReasonCode::MemoryBudgetUnknown,
            format!(
                "The class rules of this release gave no memory budget for this machine: {}.",
                if why.is_empty() {
                    "no rule applied".to_owned()
                } else {
                    why.join("; ")
                }
            ),
        ));
    };

    let card = is_a_card(profile, device);
    let pool = pool_of(rules, summary, card);
    let kept = match pool {
        MemoryPool::Vram => Kept::OnACard,
        MemoryPool::Unified => Kept::InSharedMemory,
        MemoryPool::Ram => Kept::ByTheProcessor,
    };
    let headroom_bytes = headroom(thresholds, kept)?;
    let floor = match pool {
        MemoryPool::Unified => budget_value(rules, summary)
            .filter(|value| value.from.to_string() == AVAILABLE_MEMORY)
            .and_then(|value| floor_of(value, headroom_bytes)),
        MemoryPool::Vram | MemoryPool::Ram => None,
    };
    Ok(DeviceBudget {
        // A card is named by its id. Anything else — the processor, whatever the rules call it —
        // is main memory, which has one name in a plan.
        device: if card {
            device.to_owned()
        } else {
            RAM_DEVICE.to_owned()
        },
        pool,
        budget_bytes,
        headroom_bytes,
        reserved_bytes: 0,
        floor,
    })
}

/// The figure of the usable-memory rule that answered for the best device.
fn budget_value<'a>(rules: &'a ClassRules, summary: &ProfileSummary) -> Option<&'a MemoryValue> {
    let id = summary.usable_model_memory_rule.as_deref()?;
    rules
        .usable_model_memory
        .iter()
        .find(|rule| rule.id == id)
        .map(|rule| &rule.value)
}

/// A rule's margin under what is available, as a start has to find it again (spec F06,
/// D-F06-113). `None`: neither the rule nor the thresholds keep anything.
fn floor_of(value: &MemoryValue, headroom_bytes: u64) -> Option<MemoryFloor> {
    let in_bytes = |gib: f64| whole_bytes(gib * BYTES_PER_GIB).unwrap_or(0);
    let (bytes, percent) = match (value.minus_gib, &value.minus_max) {
        (Some(gib), _) => (in_bytes(gib), None),
        (None, Some(margin)) => (in_bytes(margin.gib), Some(margin.percent)),
        (None, None) => (0, None),
    };
    MemoryFloor::stated(bytes, percent, headroom_bytes)
}

/// The memory pool the best device's budget is in.
///
/// The processor reads system memory. A card reads either memory of its own or memory it shares
/// with the processor, and which of the two is told by the fact the winning usable-memory rule
/// read: a card's own memory, or anything else. Nothing here asks what kind of card it is — the
/// class rules already decided that, and this reads their answer.
fn pool_of(rules: &ClassRules, summary: &ProfileSummary, card: bool) -> MemoryPool {
    if !card {
        return MemoryPool::Ram;
    }
    let read: Option<&FactPath> = budget_value(rules, summary).map(|value| &value.from);
    let is_card_memory = read.is_some_and(|path| {
        path.segments()
            .last()
            .is_some_and(|field| CARD_MEMORY_FIELDS.contains(&field))
    });
    if is_card_memory {
        MemoryPool::Vram
    } else {
        MemoryPool::Unified
    }
}

/// Whether `device` is the id of one of the machine's cards.
fn is_a_card(profile: &dyn Facts, device: &str) -> bool {
    let Ok(path) = CARD_IDS.parse::<FactPath>() else {
        return false;
    };
    match profile.fact(&path) {
        Some(fire_kb::FactValue::List(ids)) => ids.iter().any(|id| id.text() == Some(device)),
        _ => false,
    }
}

/// Main memory beside a card: what the probe reports as available, less its own margin.
fn main_memory(
    profile: &dyn Facts,
    thresholds: Option<&ThresholdsPolicy>,
) -> Result<DeviceBudget, Reason> {
    let available = AVAILABLE_MEMORY
        .parse::<FactPath>()
        .ok()
        .and_then(|path| number(profile, &path))
        .and_then(whole_bytes);
    let Some(available) = available else {
        return Err(Reason::new(
            ReasonCode::MemoryBudgetUnknown,
            "The probe did not report how much main memory is available, so no part of a model \
             can be planned there.",
        ));
    };
    Ok(DeviceBudget {
        device: RAM_DEVICE.to_owned(),
        pool: MemoryPool::Ram,
        budget_bytes: available,
        headroom_bytes: headroom(thresholds, Kept::BesideACard)?,
        reserved_bytes: 0,
        floor: None,
    })
}

/// Where a margin is kept: the places a model, or a part of one, can sit.
///
/// A pool is not enough to tell them apart. System memory is one pool, and it is planned in two
/// ways that are not alike: as the device the model runs on, where a class rule has already kept
/// the desktop's share out of the budget, and beside a card, where the budget is what the probe
/// reports as available and nothing has been kept at all.
///
/// The thresholds policy states one margin for each of the four, in a key named for the place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kept {
    /// On a card with memory of its own.
    OnACard,
    /// In memory a card shares with the system.
    InSharedMemory,
    /// In system memory, when the processor is the device the model runs on.
    ByTheProcessor,
    /// In system memory beside a card, for the part of a model kept off it.
    BesideACard,
}

/// The margin the thresholds policy keeps free in one place.
///
/// The policy states one for each place: a card's own memory, memory a card shares with the
/// system, the processor's path, and system memory beside a card.
///
/// In shared memory and on the processor's path the place's own key is read first. A release from
/// before that key existed states the margin of both places as system memory's, and so that is
/// what is read when the key is absent: **absent is not nought**, and a release already published
/// means what it meant. A key that is stated is never passed over for the other, whatever it
/// says.
fn headroom(thresholds: Option<&ThresholdsPolicy>, kept: Kept) -> Result<u64, Reason> {
    let stated = thresholds.and_then(|policy| policy.headroom);
    let system = stated.and_then(|headroom| headroom.ram_gib);
    let (gib, missing, place) = match kept {
        Kept::OnACard => (
            stated.and_then(|headroom| headroom.vram_gib),
            "no `headroom.vram_gib`",
            "on a card with memory of its own",
        ),
        Kept::InSharedMemory => (
            stated.and_then(|headroom| headroom.unified_gib).or(system),
            "neither `headroom.unified_gib` nor `headroom.ram_gib`",
            "in memory a card shares with the system",
        ),
        Kept::ByTheProcessor => (
            stated
                .and_then(|headroom| headroom.processor_gib)
                .or(system),
            "neither `headroom.processor_gib` nor `headroom.ram_gib`",
            "in system memory when the processor runs the model",
        ),
        Kept::BesideACard => (
            system,
            "no `headroom.ram_gib`",
            "in system memory beside a card",
        ),
    };
    gib.map(|gib| gib * BYTES_PER_GIB)
        .and_then(whole_bytes)
        .ok_or_else(|| {
            Reason::new(
                ReasonCode::HeadroomNotStated,
                format!(
                    "The thresholds policy of this release states {missing}, the margin kept \
                     {place}, and a plan without the margin is a load that fails."
                ),
            )
        })
}

/// A byte count that arrived as a number: finite and not negative, rounded up to a whole byte.
pub(crate) fn whole_bytes(value: f64) -> Option<u64> {
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    // A machine's memory is far below the point where a double stops holding a whole number of
    // bytes exactly, and the value was checked to be finite and not negative just above.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let bytes = value.ceil() as u64;
    Some(bytes)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fire_kb::profile_facts;
    use fire_types::MachineProfile;
    use fire_types::kb::{ClassesIndex, PolicyIndex};

    /// The class rules and the policy of a real release, as its compiler wrote them.
    const CLASSES: &str = include_str!("../../fire-types/tests/kb/edge-43/index/classes.json");
    const POLICY: &str = include_str!("../../fire-types/tests/kb/edge-43/index/policy.json");

    /// The machines F02 recorded.
    pub(crate) const THIS_MACHINE: &str =
        include_str!("../../fire-probe/tests/profiles/this-machine.json");
    pub(crate) const NVIDIA_SERVER: &str =
        include_str!("../../fire-probe/tests/profiles/linux-nvidia-server.json");
    pub(crate) const APPLE_LAPTOP: &str =
        include_str!("../../fire-probe/tests/profiles/apple-silicon-laptop.json");
    pub(crate) const SMALL_LAPTOP: &str =
        include_str!("../../fire-probe/tests/profiles/cpu-only-8gb-laptop.json");

    pub(crate) fn rules() -> ClassRules {
        let index: ClassesIndex = serde_json::from_str(CLASSES).unwrap();
        index.rules.unwrap()
    }

    /// The policy of the first release that states the processor's own margin. The class rules of
    /// that release are byte for byte the ones above (see the note beside the file).
    const POLICY_WITH_THE_KEY: &str =
        include_str!("../../fire-types/tests/kb/edge-45/index/policy.json");

    /// The thresholds of the last release from before the processor's margin had its own key.
    pub(crate) fn thresholds() -> ThresholdsPolicy {
        let index: PolicyIndex = serde_json::from_str(POLICY).unwrap();
        ThresholdsPolicy::from_open(index.thresholds.as_ref().unwrap()).unwrap()
    }

    /// The thresholds of the first release that states it. That release is from before memory a
    /// card shares with the system had a key of its own.
    pub(crate) fn thresholds_with_the_key() -> ThresholdsPolicy {
        let index: PolicyIndex = serde_json::from_str(POLICY_WITH_THE_KEY).unwrap();
        ThresholdsPolicy::from_open(index.thresholds.as_ref().unwrap()).unwrap()
    }

    /// The policy of a release that states a margin for every place a model can sit. Its
    /// class rules are byte for byte the ones above too.
    const POLICY_WITH_EVERY_KEY: &str =
        include_str!("../../fire-types/tests/kb/edge-53/index/policy.json");

    /// The thresholds of that release.
    pub(crate) fn thresholds_with_every_key() -> ThresholdsPolicy {
        let index: PolicyIndex = serde_json::from_str(POLICY_WITH_EVERY_KEY).unwrap();
        ThresholdsPolicy::from_open(index.thresholds.as_ref().unwrap()).unwrap()
    }

    /// A laptop whose processor graphics address a large share of system memory.
    ///
    /// No recorded machine reaches the class rules' line for such graphics, so this is the
    /// recorded small laptop with four times the memory, changed in memory and nowhere else.
    pub(crate) fn laptop_with_a_large_shared_pool() -> MachineProfile {
        let mut profile = machine(SMALL_LAPTOP);
        profile.memory.total_bytes *= 4;
        profile.memory.available_bytes = profile.memory.available_bytes.map(|bytes| bytes * 4);
        let graphics = profile.gpus.first_mut().unwrap();
        graphics.shared_memory_bytes = graphics.shared_memory_bytes.map(|bytes| bytes * 4);
        profile
    }

    fn bytes_of(gib: Option<f64>) -> u64 {
        whole_bytes(gib.unwrap() * BYTES_PER_GIB).unwrap()
    }

    pub(crate) fn machine(text: &str) -> MachineProfile {
        serde_json::from_str(text).unwrap()
    }

    /// The published headroom of a pool, in bytes, worked out here from the policy's own number.
    fn published_headroom(pool: MemoryPool) -> u64 {
        let headroom = thresholds().headroom.unwrap();
        let gib = match pool {
            MemoryPool::Vram => headroom.vram_gib.unwrap(),
            MemoryPool::Unified | MemoryPool::Ram => headroom.ram_gib.unwrap(),
        };
        whole_bytes(gib * BYTES_PER_GIB).unwrap()
    }

    #[test]
    fn a_machine_with_no_usable_card_has_one_budget_in_main_memory() {
        let profile = machine(THIS_MACHINE);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));

        let best = found.best.unwrap();
        assert_eq!(best.device, RAM_DEVICE);
        assert_eq!(best.pool, MemoryPool::Ram);
        // The budget is the class rules' own answer, not a figure re-derived here.
        assert_eq!(
            Some(best.budget_bytes),
            found.summary.usable_model_memory_bytes
        );
        assert_eq!(best.headroom_bytes, published_headroom(MemoryPool::Ram));
        assert_eq!(
            best.available_bytes(),
            best.budget_bytes - best.headroom_bytes
        );
        assert_eq!(found.beside, None, "there is no card to split a model with");

        // This release is from before the processor's margin had a key of its own, and what it
        // states for system memory is what it means for the processor: the margin above is that
        // one, to the byte, and not nought.
        assert_eq!(thresholds().headroom.unwrap().processor_gib, None);
        assert_ne!(best.headroom_bytes, 0);
    }

    #[test]
    fn with_a_processor_margin_of_nought_the_planner_has_the_usable_model_memory() {
        // The first release that states the key states nought: the class rule has already kept
        // the desktop's share out of available memory before the tier was read, and nothing is
        // kept a second time.
        let policy = thresholds_with_the_key();
        let stated = policy.headroom.unwrap();
        assert_eq!(stated.processor_gib, Some(0.0));

        let profile = machine(THIS_MACHINE);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&policy));
        let best = found.best.unwrap();
        assert_eq!(best.device, RAM_DEVICE);
        assert_eq!(best.pool, MemoryPool::Ram);
        assert_eq!(best.headroom_bytes, 0);
        // What the planner plans with is the class rules' answer and nothing less: the class and
        // the plan describe one machine.
        assert_eq!(
            Some(best.available_bytes()),
            found.summary.usable_model_memory_bytes
        );

        // Under the release before it the same machine had that much less the margin for system
        // memory, which this release still states and still means beside a card.
        let before = budgets(&rules(), &facts, Some(&thresholds())).best.unwrap();
        assert_eq!(before.budget_bytes, best.budget_bytes);
        assert_eq!(
            best.available_bytes() - before.available_bytes(),
            bytes_of(stated.ram_gib)
        );
    }

    #[test]
    fn the_processors_margin_is_the_stated_key_whatever_it_says() {
        let profile = machine(THIS_MACHINE);
        let facts = profile_facts(&profile);

        // Stated beside a margin for system memory: the key is the one read, to the byte.
        let mut policy = thresholds_with_the_key();
        let system = policy.headroom.unwrap().ram_gib;
        let own = system.map(|gib| gib / 2.0);
        policy.headroom.as_mut().unwrap().processor_gib = own;
        let best = budgets(&rules(), &facts, Some(&policy)).best.unwrap();
        assert_eq!(best.headroom_bytes, bytes_of(own));
        assert_ne!(best.headroom_bytes, bytes_of(system));

        // Stated alone: it is enough for this path, which reads nothing else.
        policy.headroom.as_mut().unwrap().ram_gib = None;
        let best = budgets(&rules(), &facts, Some(&policy)).best.unwrap();
        assert_eq!(best.headroom_bytes, bytes_of(own));

        // Stated, and not a margin: the release is broken, and the other key does not stand in
        // for one that is there.
        let mut broken = thresholds_with_the_key();
        broken.headroom.as_mut().unwrap().processor_gib = Some(-1.0);
        let error = budgets(&rules(), &facts, Some(&broken)).best.unwrap_err();
        assert_eq!(error.code, ReasonCode::HeadroomNotStated);
    }

    #[test]
    fn a_release_without_the_key_keeps_the_margin_for_system_memory_on_the_processors_path() {
        // The same release with the key taken away, in memory, is a release from before it: the
        // margin is the one for system memory again. Absent is not nought.
        let profile = machine(THIS_MACHINE);
        let facts = profile_facts(&profile);
        let mut policy = thresholds_with_the_key();
        policy.headroom.as_mut().unwrap().processor_gib = None;
        let best = budgets(&rules(), &facts, Some(&policy)).best.unwrap();
        assert_eq!(
            best.headroom_bytes,
            bytes_of(policy.headroom.unwrap().ram_gib)
        );
        assert_eq!(
            Some(best.clone()),
            budgets(&rules(), &facts, Some(&thresholds())).best.ok(),
            "exactly what the release before it gives"
        );
    }

    #[test]
    fn the_processors_margin_is_read_on_no_other_path() {
        let policy = thresholds_with_the_key();
        let stated = policy.headroom.unwrap();
        // The test can only tell the keys apart while they differ, and in this release they do.
        assert_ne!(stated.processor_gib, stated.ram_gib);
        assert_ne!(stated.processor_gib, stated.vram_gib);

        // A card with memory of its own keeps the card's margin, and the part of a model beside
        // it keeps the one for system memory: no class rule has kept anything there.
        let profile = machine(NVIDIA_SERVER);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&policy));
        assert_eq!(
            found.best.unwrap().headroom_bytes,
            bytes_of(stated.vram_gib)
        );
        let beside = found.beside.unwrap().unwrap();
        assert_eq!(beside.headroom_bytes, bytes_of(stated.ram_gib));

        // Memory a card shares with the system keeps the one for system memory too under this
        // release, which is from before that place had a key of its own.
        assert_eq!(stated.unified_gib, None);
        let profile = machine(APPLE_LAPTOP);
        let facts = profile_facts(&profile);
        let best = budgets(&rules(), &facts, Some(&policy)).best.unwrap();
        assert_eq!(best.pool, MemoryPool::Unified);
        assert_eq!(best.headroom_bytes, bytes_of(stated.ram_gib));

        // And every one of those is what the release before it gave, to the byte.
        for recorded in [NVIDIA_SERVER, APPLE_LAPTOP] {
            let profile = machine(recorded);
            let facts = profile_facts(&profile);
            assert_eq!(
                budgets(&rules(), &facts, Some(&policy)),
                budgets(&rules(), &facts, Some(&thresholds()))
            );
        }
    }

    /// The rules with one more before the others, for a graphics device that shares the system's
    /// memory: what is available now, less `margin`.
    fn rules_over_what_is_available(margin: &serde_json::Value) -> ClassRules {
        let mut rules = serde_json::to_value(rules()).unwrap();
        let mut value = serde_json::json!({ "from": "memory.available_bytes" });
        for (name, stated) in margin.as_object().unwrap() {
            value[name] = stated.clone();
        }
        rules["usable_model_memory"].as_array_mut().unwrap().insert(
            0,
            serde_json::json!({
                "id": "shared",
                "when": { "fact": "summary.best_device_rule", "eq": "unified" },
                "value": value,
            }),
        );
        serde_json::from_value(rules).unwrap()
    }

    #[test]
    fn a_budget_from_what_is_available_carries_its_margin_as_the_floor_of_a_start() {
        const GIB: u64 = 1 << 30;
        let mut profile = machine(APPLE_LAPTOP);
        profile.memory.available_bytes = Some(100 * GIB);
        let facts = profile_facts(&profile);
        let policy = thresholds_with_every_key();

        let shared = rules_over_what_is_available(
            &serde_json::json!({ "minus_max": { "gib": 8, "percent": 12.5 } }),
        );
        let best = budgets(&shared, &facts, Some(&policy)).best.unwrap();
        assert_eq!(best.pool, MemoryPool::Unified);
        let floor = best.floor.unwrap();
        assert_eq!(
            floor,
            MemoryFloor {
                bytes: 8 * GIB,
                share_per_10000: Some(1250),
                headroom_bytes: None,
            }
        );
        // With the same memory available, a start has room for exactly what the plan had.
        assert_eq!(100 * GIB - floor.kept(100 * GIB), best.available_bytes());

        // A fixed margin, and what the thresholds keep on top of it.
        let shared = rules_over_what_is_available(&serde_json::json!({ "minus_gib": 6 }));
        let mut keeping = policy.clone();
        keeping.headroom.as_mut().unwrap().unified_gib = Some(2.0);
        let best = budgets(&shared, &facts, Some(&keeping)).best.unwrap();
        let floor = best.floor.unwrap();
        assert_eq!(
            (floor.bytes, floor.share_per_10000, floor.headroom_bytes),
            (6 * GIB, None, Some(2 * GIB))
        );
        assert_eq!(100 * GIB - floor.kept(100 * GIB), best.available_bytes());

        // A rule that keeps nothing states no floor.
        let shared = rules_over_what_is_available(&serde_json::json!({}));
        let best = budgets(&shared, &facts, Some(&policy)).best.unwrap();
        assert_eq!(best.floor, None);
    }

    #[test]
    fn a_budget_from_anything_else_states_no_floor() {
        // The processor's budget comes from what is available too, and a start on it is checked
        // as it was: the floor is for memory a graphics device shares.
        for recorded in [THIS_MACHINE, NVIDIA_SERVER, APPLE_LAPTOP, SMALL_LAPTOP] {
            let profile = machine(recorded);
            let facts = profile_facts(&profile);
            let found = budgets(&rules(), &facts, Some(&thresholds_with_every_key()));
            assert_eq!(found.best.unwrap().floor, None);
            if let Some(beside) = found.beside {
                assert_eq!(beside.unwrap().floor, None);
            }
        }
        let profile = laptop_with_a_large_shared_pool();
        let facts = profile_facts(&profile);
        let best = budgets(&rules(), &facts, Some(&thresholds_with_every_key()))
            .best
            .unwrap();
        assert_eq!((best.pool, best.floor), (MemoryPool::Unified, None));
    }

    #[test]
    fn with_a_shared_memory_margin_of_nought_the_planner_has_the_usable_model_memory() {
        // The release that states the key states nought: both class rules for memory a card
        // shares with the system have already kept the system's share before the tier was read.
        let policy = thresholds_with_every_key();
        let stated = policy.headroom.unwrap();
        assert_eq!(stated.unified_gib, Some(0.0));

        // Both paths into that memory: the recorded machine whose platform says its memory is
        // unified, and processor graphics with a large share of system memory.
        let unified = machine(APPLE_LAPTOP);
        let integrated = laptop_with_a_large_shared_pool();
        let mut winning_rules = Vec::new();
        for profile in [&unified, &integrated] {
            let facts = profile_facts(profile);
            let found = budgets(&rules(), &facts, Some(&policy));
            let best = found.best.unwrap();
            assert_eq!(best.pool, MemoryPool::Unified);
            assert_ne!(best.device, RAM_DEVICE, "the card is what runs the model");
            assert_eq!(best.headroom_bytes, 0);
            // What the planner plans with is the class rules' answer and nothing less.
            assert_eq!(
                Some(best.available_bytes()),
                found.summary.usable_model_memory_bytes
            );
            assert_eq!(found.beside, None, "nothing is split with a shared pool");

            // Under the release before it the same machine had that much less the margin for
            // system memory, which this release still states and still means beside a card.
            let before = budgets(&rules(), &facts, Some(&thresholds_with_the_key()))
                .best
                .unwrap();
            assert_eq!(before.budget_bytes, best.budget_bytes);
            assert_eq!(
                best.available_bytes() - before.available_bytes(),
                bytes_of(stated.ram_gib)
            );
            winning_rules.push(found.summary.usable_model_memory_rule.unwrap());
        }
        // Two different class rules answered: the two machines are the two paths, not one twice.
        assert_ne!(winning_rules[0], winning_rules[1]);
    }

    #[test]
    fn the_shared_memory_margin_is_the_stated_key_and_system_memorys_when_it_is_absent() {
        let profile = machine(APPLE_LAPTOP);
        let facts = profile_facts(&profile);

        // Stated beside a margin for system memory: the key is the one read, to the byte.
        let mut policy = thresholds_with_every_key();
        let system = policy.headroom.unwrap().ram_gib;
        let own = system.map(|gib| gib / 2.0);
        policy.headroom.as_mut().unwrap().unified_gib = own;
        let best = budgets(&rules(), &facts, Some(&policy)).best.unwrap();
        assert_eq!(best.headroom_bytes, bytes_of(own));
        assert_ne!(best.headroom_bytes, bytes_of(system));

        // Stated alone: it is enough for this place, which reads nothing else.
        policy.headroom.as_mut().unwrap().ram_gib = None;
        let best = budgets(&rules(), &facts, Some(&policy)).best.unwrap();
        assert_eq!(best.headroom_bytes, bytes_of(own));

        // Stated, and not a margin: the release is broken, and the other key does not stand in.
        let mut broken = thresholds_with_every_key();
        broken.headroom.as_mut().unwrap().unified_gib = Some(-1.0);
        let error = budgets(&rules(), &facts, Some(&broken)).best.unwrap_err();
        assert_eq!(error.code, ReasonCode::HeadroomNotStated);

        // Taken away, in memory: a release from before the key. The margin is system memory's
        // again, and the budget is exactly what the release before it gives. Absent is not
        // nought.
        let mut without = thresholds_with_every_key();
        without.headroom.as_mut().unwrap().unified_gib = None;
        assert_eq!(
            budgets(&rules(), &facts, Some(&without)),
            budgets(&rules(), &facts, Some(&thresholds_with_the_key()))
        );
        assert_eq!(
            budgets(&rules(), &facts, Some(&without))
                .best
                .unwrap()
                .headroom_bytes,
            bytes_of(system)
        );

        // With neither stated there is no budget, and the sentence names both keys.
        without.headroom.as_mut().unwrap().ram_gib = None;
        let error = budgets(&rules(), &facts, Some(&without)).best.unwrap_err();
        assert_eq!(error.code, ReasonCode::HeadroomNotStated);
        assert!(error.detail.contains("headroom.unified_gib"));
        assert!(error.detail.contains("headroom.ram_gib"));
    }

    #[test]
    fn the_shared_memory_margin_is_read_in_no_other_place() {
        let policy = thresholds_with_every_key();
        let before = thresholds_with_the_key();
        // The key is the one thing the two releases' margins differ in.
        let mut same_but_for_the_key = policy.headroom.unwrap();
        same_but_for_the_key.unified_gib = None;
        assert_eq!(Some(same_but_for_the_key), before.headroom);

        // The processor's path, a card's own memory and system memory beside a card are to the
        // byte what the release before gave them, on every recorded machine that takes them.
        for recorded in [THIS_MACHINE, SMALL_LAPTOP, NVIDIA_SERVER] {
            let profile = machine(recorded);
            let facts = profile_facts(&profile);
            let found = budgets(&rules(), &facts, Some(&policy));
            assert_ne!(found.best.as_ref().unwrap().pool, MemoryPool::Unified);
            assert_eq!(found, budgets(&rules(), &facts, Some(&before)));
        }
    }

    #[test]
    fn a_card_with_memory_of_its_own_is_named_by_its_id_and_has_main_memory_beside_it() {
        let profile = machine(NVIDIA_SERVER);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));

        let best = found.best.unwrap();
        assert_eq!(best.pool, MemoryPool::Vram);
        assert_eq!(
            Some(best.device.as_str()),
            found.summary.best_device_id.as_deref()
        );
        assert!(
            profile
                .gpus
                .iter()
                .any(|card| card.id.as_str() == best.device),
            "the device is one of the profile's cards"
        );
        assert_eq!(best.headroom_bytes, published_headroom(MemoryPool::Vram));

        let beside = found.beside.unwrap().unwrap();
        assert_eq!(beside.device, RAM_DEVICE);
        assert_eq!(beside.pool, MemoryPool::Ram);
        assert_eq!(Some(beside.budget_bytes), profile.memory.available_bytes);
        assert_eq!(beside.headroom_bytes, published_headroom(MemoryPool::Ram));
    }

    #[test]
    fn unified_memory_is_main_memory_reached_through_the_card() {
        let profile = machine(APPLE_LAPTOP);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let best = found.best.unwrap();
        // The rule that won read the share of main memory the graphics processor addresses, so
        // the pool is the shared one and the margin is main memory's — and the device is still
        // the card, because that is what runs the model.
        assert_eq!(best.pool, MemoryPool::Unified);
        assert_eq!(
            Some(best.device.as_str()),
            found.summary.best_device_id.as_deref()
        );
        assert_ne!(best.device, RAM_DEVICE);
        assert_eq!(best.headroom_bytes, published_headroom(MemoryPool::Ram));
        assert_eq!(found.beside, None);
    }

    #[test]
    fn without_a_stated_headroom_there_is_no_budget() {
        let profile = machine(THIS_MACHINE);
        let facts = profile_facts(&profile);

        let none = budgets(&rules(), &facts, None);
        assert_eq!(none.best.unwrap_err().code, ReasonCode::HeadroomNotStated);

        let mut silent = thresholds();
        silent.headroom = None;
        let found = budgets(&rules(), &facts, Some(&silent));
        assert_eq!(found.best.unwrap_err().code, ReasonCode::HeadroomNotStated);

        // A margin stated for the other kind of memory does not stand in for this one.
        let mut other = thresholds();
        other.headroom.as_mut().unwrap().ram_gib = None;
        let found = budgets(&rules(), &facts, Some(&other));
        let error = found.best.unwrap_err();
        assert_eq!(error.code, ReasonCode::HeadroomNotStated);
        assert!(error.detail.contains("headroom.ram_gib"));
        // On the processor's path either of two keys would have done, and the sentence names
        // both, so that whoever reads it knows which one a newer release states.
        assert!(error.detail.contains("headroom.processor_gib"));

        // Beside a card only the one for system memory will do: the processor's own key is not
        // read there, stated or not.
        let profile = machine(NVIDIA_SERVER);
        let facts = profile_facts(&profile);
        let mut only_the_processors = thresholds_with_the_key();
        only_the_processors.headroom.as_mut().unwrap().ram_gib = None;
        let found = budgets(&rules(), &facts, Some(&only_the_processors));
        assert!(found.best.is_ok(), "the card's own margin is still stated");
        let error = found.beside.unwrap().unwrap_err();
        assert_eq!(error.code, ReasonCode::HeadroomNotStated);
        assert!(error.detail.contains("headroom.ram_gib"));
        assert!(!error.detail.contains("headroom.processor_gib"));
    }

    #[test]
    fn a_machine_the_rules_cannot_answer_for_has_no_budget_and_says_why() {
        let mut profile = machine(THIS_MACHINE);
        // What a probe that could not read free memory would report.
        profile.memory.available_bytes = None;
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let error = found.best.unwrap_err();
        assert_eq!(error.code, ReasonCode::MemoryBudgetUnknown);
        assert!(
            error.detail.contains("memory.available_bytes"),
            "the sentence names the fact that was missing: {}",
            error.detail
        );
    }

    #[test]
    fn a_number_that_is_not_one_is_never_a_byte_count() {
        assert_eq!(whole_bytes(f64::NAN), None);
        assert_eq!(whole_bytes(-1.0), None);
        assert_eq!(whole_bytes(f64::INFINITY), None);
        assert_eq!(whole_bytes(0.0), Some(0));
        assert_eq!(whole_bytes(1.5), Some(2), "a part of a byte is a byte");
    }

    #[test]
    fn the_small_laptop_has_less_to_plan_with_than_its_headroom_leaves() {
        // A recorded machine with eight gibibytes: the class rules give it a budget, and the
        // published margin takes most or all of it. Whatever is left is what the planner gets;
        // the subtraction never wraps.
        let profile = machine(SMALL_LAPTOP);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let best = found.best.unwrap();
        assert!(best.available_bytes() <= best.budget_bytes);
    }
}
