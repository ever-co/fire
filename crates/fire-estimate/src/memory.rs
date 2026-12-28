// SPDX-License-Identifier: Apache-2.0
//! The memory planner (spec F06, D-F06-8 to D-F06-13).
//!
//! For one model file: weights, context cache, fixed state, the engine's buffers, and the margin
//! on every device it touches. Context is an outcome of fit — the intent's working context is
//! reserved first, and the placement is then given the largest context it holds.
//!
//! Every input is the knowledge base's or the probe's: the file's size from its pin, the cache
//! from the model entry's layer groups, the buffers from the engine's article, the budget from
//! the class rules, the margin from the thresholds policy. The arithmetic is this module's, and
//! nothing else is.

use fire_types::calibration::WorkingSetCalibration;
use fire_types::kb::BufferBasis;
use fire_types::kb::{
    AttentionGroup, AttentionKind, ModelArchitecture, ModelEntry, Slot, ThresholdsPolicy,
};
use fire_types::{
    BufferEvidence, DeviceFill, DeviceMemory, KbRef, MemoryPlan, PlacementKind, Reason, ReasonCode,
    WorkingSetEvidence,
};

use crate::budget::{Budgets, DeviceBudget, whole_bytes};
use crate::buffers::{EngineBuffers, Sizing, size};
use crate::text::{gib, place};

/// A cached head keeps two tensors: a key and a value.
const KV_TENSORS: u64 = 2;

/// A 16-bit value is two bytes. The model entry's cache figures are at this precision.
const F16_BYTES: u64 = 2;

/// The bytes in a gibibyte, the unit a working-set term's size is stated in.
const BYTES_PER_GIB: f64 = 1_073_741_824.0;

/// The bytes of context cache a model keeps at `context` tokens, at 16-bit precision.
///
/// The cache is summed per layer group, never over "every layer" (spec F06, D-F06-9):
///
/// * a `full` group costs `layers × 2 × kv_heads × head_dim × 2` bytes per token;
/// * a `sliding` group costs the same per token, for at most its `window` tokens;
/// * a `linear` group costs nothing per token (its state is [`state_bytes`]).
///
/// `kv_heads`, `head_dim` and `window` are per layer; `layers` is per group. Where an entry with
/// no sliding group states `kv_bytes_per_token_f16`, that figure wins: it is the one an engine's
/// log confirmed. Where a group lacks its head count or width, the stated figure is used for the
/// whole context, which over-counts and never under-counts. `None` when the entry gives neither.
pub fn kv_bytes(architecture: &ModelArchitecture, context: u64) -> Option<u64> {
    kv_bytes_shared(architecture, context, 1)
}

/// The bytes of context cache `sequences` sequences keep on one shared cache of `context` tokens,
/// at 16-bit precision (spec F06, D-F06-47a).
///
/// A `full` group keeps `context` tokens once: every sequence may use all of it, and together they
/// never hold more. A `sliding` group keeps a window per sequence, and never more than the whole
/// cache. A `linear` group costs nothing per token. With one sequence it is [`kv_bytes`].
pub fn kv_bytes_shared(
    architecture: &ModelArchitecture,
    context: u64,
    sequences: u64,
) -> Option<u64> {
    let stated = architecture
        .kv_bytes_per_token_f16
        .map(|per_token| per_token.saturating_mul(context));
    let windowed = architecture
        .attention
        .iter()
        .any(|group| group.kind == AttentionKind::Sliding);
    if !windowed && stated.is_some() {
        return stated;
    }

    let mut total: u64 = 0;
    for group in &architecture.attention {
        let tokens = match group.kind {
            AttentionKind::Linear => continue,
            AttentionKind::Full => context,
            // A window that is not stated cannot cap anything: the group is counted in full.
            AttentionKind::Sliding => group.window.map_or(context, |window| {
                window
                    .min(context)
                    .saturating_mul(sequences.max(1))
                    .min(context)
            }),
        };
        let Some(per_token) = group_bytes_per_token(group) else {
            return stated;
        };
        total = total.saturating_add(per_token.saturating_mul(tokens));
    }
    Some(total)
}

/// The cache one token costs in a group that keeps keys and values, at 16-bit precision: `None`
/// when the group does not say its heads or their width.
fn group_bytes_per_token(group: &AttentionGroup) -> Option<u64> {
    let (heads, width) = (group.kv_heads?, group.head_dim?);
    Some(
        u64::from(group.layers)
            .saturating_mul(KV_TENSORS)
            .saturating_mul(u64::from(heads))
            .saturating_mul(u64::from(width))
            .saturating_mul(F16_BYTES),
    )
}

/// The fixed state a model keeps per sequence, whatever the context: the sum of
/// `state_bytes_per_seq` over its linear groups. The figure is per group, not per layer.
pub fn state_bytes(architecture: &ModelArchitecture) -> u64 {
    architecture
        .attention
        .iter()
        .filter(|group| group.kind == AttentionKind::Linear)
        .filter_map(|group| group.state_bytes_per_seq)
        .fold(0, u64::saturating_add)
}

/// What one sequence holds that cannot be cut back to an earlier token, whatever the context:
/// the fixed state of its linear groups and the cache of its sliding groups at their window. A
/// full group can be cut back anywhere and adds nothing.
///
/// An engine that keeps copies of it, to reuse a conversation's earlier turns without reading
/// them again, says how many in a buffer term (`snapshots_per_sequence`); one copy is this.
/// `None` when a sliding group does not say its heads, their width or its window, because its
/// part cannot then be sized.
pub fn snapshot_bytes(architecture: &ModelArchitecture) -> Option<u64> {
    let mut total = state_bytes(architecture);
    for cache in sliding_caches(architecture)? {
        total = total.saturating_add(cache.bytes_per_token.saturating_mul(cache.window));
    }
    Some(total)
}

/// One sliding group's cache, as an engine's buffer terms read it (spec F06, D-F06-62).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlidingCache {
    /// The group's window, in tokens.
    pub window: u64,
    /// What one token costs in the group's cache, at 16-bit precision.
    pub bytes_per_token: u64,
}

/// Every sliding group's window and cost a token, in the entry's order: empty for a model with
/// no sliding group. `None` when a sliding group does not say its heads, their width or its
/// window, because its cache then has no size a term could be counted against.
pub fn sliding_caches(architecture: &ModelArchitecture) -> Option<Vec<SlidingCache>> {
    architecture
        .attention
        .iter()
        .filter(|group| group.kind == AttentionKind::Sliding)
        .map(|group| {
            Some(SlidingCache {
                window: group.window?,
                bytes_per_token: group_bytes_per_token(group)?,
            })
        })
        .collect()
}

/// Plans the memory of one model file.
///
/// `min_context` is the intent's working context: it is reserved first, and the context then
/// grows in whole multiples of it as far as the placement holds, never past the model's native
/// length. With none, nothing is reserved and the context is the largest that fits.
///
/// Two placements are tried, in order: everything on the best device; then, where the best device
/// is a card with memory of its own, as many whole layers on the card as fit and the rest in main
/// memory.
///
/// # Errors
///
/// Every reason the file cannot be planned, each with its code: the entry lacks its context or
/// its layers, the cache or the engine's buffers cannot be sized, there is no budget or no stated
/// margin, the native context is shorter than the working context, or it does not fit.
pub fn plan_memory(
    entry: &ModelEntry,
    weights_bytes: u64,
    buffers: &EngineBuffers<'_>,
    budgets: &Budgets,
    min_context: Option<u64>,
) -> Result<MemoryPlan, Vec<Reason>> {
    plan_memory_for(entry, weights_bytes, buffers, budgets, min_context, 1)
}

/// [`plan_memory`] for `sequences` sequences sharing one cache (spec F06, D-F06-47a): the cache
/// of the layers that attend over the whole context once, a window per sequence for the others,
/// the fixed state, the engine's output rows and its saved copies of a sequence once per sequence
/// (D-F06-61). Nought or one is one sequence, which is [`plan_memory`].
///
/// # Errors
///
/// As [`plan_memory`].
pub fn plan_memory_for(
    entry: &ModelEntry,
    weights_bytes: u64,
    buffers: &EngineBuffers<'_>,
    budgets: &Budgets,
    min_context: Option<u64>,
    sequences: u32,
) -> Result<MemoryPlan, Vec<Reason>> {
    plan_transformer(
        entry,
        weights_bytes,
        buffers,
        budgets,
        ContextRule::Grows(min_context),
        sequences,
        None,
    )
}

/// How a slot's context is served (spec F06, D-F06-64).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextRule {
    /// `text`: the working context is reserved, and the context grows to what fits (D-F06-12).
    Grows(Option<u64>),
    /// Recheck a text plan without spending newly available memory on extra context.
    Reviewed {
        /// Same minimum and step as a fresh plan.
        minimum: Option<u64>,
        /// Tokens in the reviewed plan.
        maximum: u64,
    },
    /// `embeddings`, `rerank`, `realtime`: exactly this many tokens, which must fit or the
    /// candidate does not (D-F06-65). Never split between a card and main memory.
    Fixed(u64),
}

impl ContextRule {
    pub(crate) fn text(minimum: Option<u64>, reviewed: Option<u64>) -> Self {
        match reviewed {
            Some(maximum) => Self::Reviewed { minimum, maximum },
            None => Self::Grows(minimum),
        }
    }

    fn limits(self, native: u64) -> (u64, Option<u64>, u64) {
        let (minimum, maximum) = match self {
            Self::Fixed(tokens) => return (tokens.max(1), None, native),
            Self::Grows(minimum) => (minimum, native),
            Self::Reviewed { minimum, maximum } => (minimum, maximum),
        };
        // A missing working context leaves the cache free to grow one token at a time.
        let step = minimum.filter(|tokens| *tokens > 0);
        let floor = step.unwrap_or(1);
        (floor, step, maximum.max(floor).min(native))
    }
}

/// The memory of a transformer of any slot: [`plan_memory_for`] for `text`, and at a fixed
/// context for `embeddings`, `rerank` and `realtime` (spec F06, D-F06-65), with the model's
/// working set beside it where its slot holds one (`realtime`).
///
/// # Errors
///
/// As [`plan_memory`]; at a fixed context, a model that does not fit whole on the best device
/// does not fit, and the sentence says that only text is split.
pub fn plan_transformer(
    entry: &ModelEntry,
    weights_bytes: u64,
    buffers: &EngineBuffers<'_>,
    budgets: &Budgets,
    rule: ContextRule,
    sequences: u32,
    working: Option<&WorkingSetPlan>,
) -> Result<MemoryPlan, Vec<Reason>> {
    let sequences = sequences.max(1);
    let (Some(context), Some(architecture)) = (entry.context, entry.architecture.as_ref()) else {
        return Err(vec![Reason::new(
            ReasonCode::PlanningFieldsMissing,
            format!(
                "The entry of `{}` lacks its `context` or its `architecture`, so its memory \
                 cannot be planned.",
                entry.id
            ),
        )]);
    };
    if architecture.layers == 0 {
        return Err(vec![Reason::new(
            ReasonCode::PlanningFieldsMissing,
            format!("The entry of `{}` states no layers.", entry.id),
        )]);
    }

    let native = context.native;
    let (floor, step, ceiling) = rule.limits(native);
    let fixed = matches!(rule, ContextRule::Fixed(_));
    if !fixed && native < floor {
        return Err(vec![Reason::new(
            ReasonCode::NativeContextBelowIntentMinimum,
            format!(
                "The native context of `{}` is {native} tokens, and this intent reserves a \
                 working context of {floor}.",
                entry.id
            ),
        )]);
    }
    if kv_bytes(architecture, floor).is_none() {
        return Err(vec![Reason::new(
            ReasonCode::ContextCacheUnknown,
            format!(
                "The entry of `{}` gives neither the heads and width of every layer group nor a \
                 cache size per token, so its context cache cannot be sized.",
                entry.id
            ),
        )]);
    }
    // What the engine holds beyond weights, cache and state: its article's terms, for this
    // model. An article that states none plans none; one that cannot be sized plans nothing.
    let evidence = match buffers {
        EngineBuffers::NotStated => None,
        // Every term per sequence is multiplied by the plan's sequences where it is sized
        // (D-F06-61).
        EngineBuffers::Stated(engine) => Some(
            size(
                engine,
                &entry.id,
                &Sizing {
                    slot: Some(entry.slot),
                    ..Sizing::of(architecture, u64::from(sequences))
                },
            )
            .map_err(|reason| vec![reason])?,
        ),
        EngineBuffers::Unreadable(reason) => return Err(vec![reason.clone()]),
    };
    let best = budgets
        .best
        .as_ref()
        .map_err(|reason| vec![reason.clone()])?;

    let model = Model {
        architecture,
        fixed,
        working: working.cloned(),
        sequences,
        weights: weights_bytes,
        state: state_bytes(architecture).saturating_mul(u64::from(sequences)),
        buffers: evidence.as_ref().map(|terms| {
            terms
                .iter()
                .map(|term| term.bytes)
                .fold(0, u64::saturating_add)
        }),
        evidence: evidence.unwrap_or_default(),
        native,
        ceiling,
        floor,
        step,
    };

    if let Some(plan) = model.full(best) {
        return Ok(plan);
    }

    let mut reasons = Vec::new();
    if fixed {
        // Only text is split between a card and main memory (D-F06-64).
        return Err(vec![model.does_not_fit(&entry.id, best, budgets)]);
    }
    match &budgets.beside {
        Some(Ok(beside)) => {
            if let Some(plan) = model.split(best, beside) {
                return Ok(plan);
            }
        }
        // The best device alone is too small, and the other half of a split has no budget: say
        // both, because the second is why the first was final.
        Some(Err(reason)) => reasons.push(reason.clone()),
        None => {}
    }

    reasons.insert(0, model.does_not_fit(&entry.id, best, budgets));
    Err(reasons)
}

/// One model file, with everything the placements need of it.
struct Model<'a> {
    architecture: &'a ModelArchitecture,
    /// Whether the context is fixed (D-F06-65): then `floor` is the context, it is never grown,
    /// and the model is never split.
    fixed: bool,
    /// The model's working set, where its slot holds one (D-F06-67).
    working: Option<WorkingSetPlan>,
    /// How many sequences share the cache: one unless a workload says more (D-F06-47a).
    sequences: u32,
    weights: u64,
    state: u64,
    /// The engine's buffers, summed. `None` when the engine's article states none.
    buffers: Option<u64>,
    /// The terms of that sum, each with what it rests on.
    evidence: Vec<BufferEvidence>,
    native: u64,
    ceiling: u64,
    floor: u64,
    step: Option<u64>,
}

/// How many sequences a memory plan is computed for unless a workload says more: one cache of
/// `context` tokens and one sequence's state (spec F06, D-F06-26, D-F06-47a). It is stated in each
/// plan (`MemoryPlan::sequences`), so that nobody who reads a plan has to assume it.
pub const SEQUENCES_PLANNED: u32 = 1;

impl Model<'_> {
    fn kv(&self, context: u64) -> u64 {
        // Checked before a `Model` is built: the cache of this architecture can be sized.
        kv_bytes_shared(self.architecture, context, u64::from(self.sequences)).unwrap_or(u64::MAX)
    }

    fn needed_in_full(&self, context: u64) -> u64 {
        self.weights
            .saturating_add(self.state)
            .saturating_add(self.kv(context))
            .saturating_add(self.buffers.unwrap_or_default())
            .saturating_add(self.working_bytes())
    }

    fn working_bytes(&self) -> u64 {
        self.working.as_ref().map_or(0, |working| working.bytes)
    }

    /// Why the file fits nowhere, with the figures that decided it: what it needs at the working
    /// context, what the best device allows, and by how much it is short — to the byte, because
    /// a shortfall of one byte is still a shortfall.
    fn does_not_fit(&self, id: &str, best: &DeviceBudget, budgets: &Budgets) -> Reason {
        let needed = self.needed_in_full(self.floor);
        let short = needed.saturating_sub(best.available_bytes());
        let split = match &budgets.beside {
            _ if self.fixed => only_text_is_split().to_owned(),
            Some(Ok(beside)) => format!(
                " Split by layers with main memory, which allows {}, it still does not fit.",
                gib(beside.available_bytes())
            ),
            _ => String::new(),
        };
        let reserved = held_by_others(best);
        let shared = if self.sequences > SEQUENCES_PLANNED {
            format!(" shared by {} sequences", self.sequences)
        } else {
            String::new()
        };
        Reason::new(
            ReasonCode::DoesNotFit,
            format!(
                "At a context of {} tokens{shared} `{id}` needs {} (weights {}, context cache {}, state \
                 {}{}{}), and {} allows {} ({} less a margin of {}{}): it is short by {} \
                 ({short} B).{split}",
                self.floor,
                gib(needed),
                gib(self.weights),
                gib(self.kv(self.floor)),
                gib(self.state),
                self.buffers
                    .map(|bytes| format!(", the engine's buffers {}", gib(bytes)))
                    .unwrap_or_default(),
                self.working
                    .as_ref()
                    .map(|working| format!(", its working set {}", gib(working.bytes)))
                    .unwrap_or_default(),
                place(&best.device),
                gib(best.available_bytes()),
                gib(best.budget_bytes),
                gib(best.headroom_bytes),
                reserved,
                gib(short),
            ),
        )
    }

    /// Everything on the best device.
    fn full(&self, best: &DeviceBudget) -> Option<MemoryPlan> {
        let room = best.available_bytes();
        let fits = |context: u64| self.needed_in_full(context) <= room;
        let context = self.served_context(fits)?;
        let kv = self.kv(context);
        let mut device = device(best, self.weights, kv, self.state, self.buffers);
        if let Some(working) = &self.working {
            with_working_set(&mut device, best, working.bytes);
        }
        Some(self.plan(
            PlacementKind::Full,
            context,
            self.architecture.layers,
            vec![device],
        ))
    }

    /// As many whole layers on the card as fit at the working context, at least one and not all
    /// of them, and the rest in main memory. Weights and cache are split in proportion to the
    /// layers on each side; the state stays with the card.
    fn split(&self, card: &DeviceBudget, beside: &DeviceBudget) -> Option<MemoryPlan> {
        let layers = self.architecture.layers;
        let fits = |on_card: u32, context: u64| {
            let (card_weights, ram_weights) = share(self.weights, on_card, layers);
            let (card_kv, ram_kv) = share(self.kv(context), on_card, layers);
            card_weights
                .saturating_add(card_kv)
                .saturating_add(self.state)
                .saturating_add(self.buffers.unwrap_or_default())
                <= card.available_bytes()
                && ram_weights.saturating_add(ram_kv) <= beside.available_bytes()
        };
        let on_card = (1..layers)
            .rev()
            .find(|on_card| fits(*on_card, self.floor))?;
        let context = self.served_context(|context| fits(on_card, context))?;

        let (card_weights, ram_weights) = share(self.weights, on_card, layers);
        let (card_kv, ram_kv) = share(self.kv(context), on_card, layers);
        Some(self.plan(
            PlacementKind::PartialOffload,
            context,
            on_card,
            vec![
                // The engine's buffers are planned once, on the best device. Where the
                // article states them the other device says nought, not nothing.
                device(card, card_weights, card_kv, self.state, self.buffers),
                device(beside, ram_weights, ram_kv, 0, self.buffers.map(|_| 0)),
            ],
        ))
    }

    /// The context a placement serves: the largest that fits, between the working context and
    /// the native length, in whole multiples of the working context — or the native length
    /// itself when all of it fits. `None` when not even the working context fits.
    fn served_context(&self, fits: impl Fn(u64) -> bool) -> Option<u64> {
        if !fits(self.floor) {
            return None;
        }
        if self.fixed {
            return Some(self.floor);
        }
        // The cache only grows with the context, so what fits is one unbroken range from the
        // floor: find its upper end.
        let (mut holds, mut over) = (self.floor, self.ceiling.saturating_add(1));
        while over - holds > 1 {
            let middle = holds + (over - holds) / 2;
            if fits(middle) {
                holds = middle;
            } else {
                over = middle;
            }
        }
        Some(match self.step {
            Some(step) if holds < self.native => holds / step * step,
            _ => holds,
        })
    }

    fn plan(
        &self,
        placement: PlacementKind,
        context: u64,
        layers_on_best_device: u32,
        devices: Vec<DeviceMemory>,
    ) -> MemoryPlan {
        // The note states the margin it points at. A release may keep none in a place — on the
        // processor's path the class rule kept the desktop's share before the budget was read —
        // and "the margin is the only allowance" would then promise an allowance that is not
        // in the plan.
        let margins: Vec<String> = devices
            .iter()
            .map(|device| {
                format!(
                    "{} for {}",
                    gib(device.headroom_bytes),
                    place(&device.device)
                )
            })
            .collect();
        let mut notes = Vec::new();
        if self.buffers.is_none() {
            notes.push(Reason::new(
                ReasonCode::BuffersNotStated,
                format!(
                    "This release states no size for an engine's compute buffers, so none is \
                     planned: the margin kept free ({}) is the only allowance for them.",
                    margins.join(" and ")
                ),
            ));
        }
        notes.extend(self.proposed_buffers(&devices));
        if let Some(working) = &self.working {
            notes.extend(working.proposed(&devices));
        }
        notes.extend(reserved_note(&devices));
        if !self.fixed && context < self.native {
            notes.push(Reason::new(
                ReasonCode::ContextBelowNative,
                format!(
                    "Memory holds a context of {context} tokens; the model's native length is {}.",
                    self.native
                ),
            ));
        }
        MemoryPlan {
            placement,
            context: Some(context),
            context_native: Some(self.native),
            layers: Some(self.architecture.layers),
            layers_on_best_device: Some(layers_on_best_device),
            sequences: Some(self.sequences),
            total_bytes: devices
                .iter()
                .map(|device| device.planned_bytes)
                .fold(0, u64::saturating_add),
            devices,
            buffers: self.evidence.clone(),
            notes,
            working_set: self
                .working
                .as_ref()
                .map(|working| working.evidence.clone())
                .unwrap_or_default(),
        }
    }

    /// The note a plan carries when part of the buffers it sets aside is a proposal: how much of
    /// the sum that is, where it is planned, and what the knowledge base says of each such term.
    fn proposed_buffers(&self, devices: &[DeviceMemory]) -> Option<Reason> {
        proposed_terms(&self.evidence, self.buffers, devices)
    }
}

/// The note a plan carries when part of the buffers it sets aside is a proposal: how much of the
/// sum that is, where it is planned, and what the knowledge base says of each such term.
fn proposed_terms(
    evidence: &[BufferEvidence],
    buffers: Option<u64>,
    devices: &[DeviceMemory],
) -> Option<Reason> {
    {
        let proposed: Vec<&BufferEvidence> = evidence
            .iter()
            .filter(|term| term.basis == BufferBasis::Proposal)
            .collect();
        let (first, total) = (proposed.first()?, buffers?);
        let part = proposed
            .iter()
            .map(|term| term.bytes)
            .fold(0, u64::saturating_add);
        let said: Vec<String> = proposed
            .iter()
            .map(|term| match &term.note {
                Some(note) => format!("of `{}`: {note}", term.term),
                None => format!("nothing of `{}`.", term.term),
            })
            .collect();
        Some(Reason::new(
            ReasonCode::BuffersAreAProposal,
            format!(
                "Of the {} set aside for the buffers of `{}` on {}, {} is a proposal: no \
                 measurement stands behind it. The knowledge base says {}",
                gib(total),
                first.engine.as_str(),
                devices
                    .first()
                    .map_or("the best device", |device| place(&device.device)),
                gib(part),
                said.join(" And ")
            ),
        ))
    }
}

/// What a sentence of a model that is not split says (D-F06-64).
fn only_text_is_split() -> &'static str {
    " Only a text model is split between a card and main memory, so this one is planned whole or \
     not at all."
}

/// What a shortfall's sentence says of the memory other slots hold on the device (D-F06-69).
fn held_by_others(best: &DeviceBudget) -> String {
    if best.reserved_bytes == 0 {
        String::new()
    } else {
        format!(
            ", and less {} that other slots of the plan hold there",
            gib(best.reserved_bytes)
        )
    }
}

/// What other slots held on a device a plan was made against: its budget less the margin, the
/// plan and what is left (D-F06-69). Nought where nothing was reserved.
fn reserved_on(device: &DeviceMemory) -> u64 {
    device
        .budget_bytes
        .saturating_sub(device.headroom_bytes)
        .saturating_sub(device.planned_bytes)
        .saturating_sub(device.spare_bytes)
}

/// The note of a plan made against a budget other slots had reduced (D-F06-69): how much, and on
/// which device.
fn reserved_note(devices: &[DeviceMemory]) -> Option<Reason> {
    let held: Vec<String> = devices
        .iter()
        .filter(|device| reserved_on(device) > 0)
        .map(|device| format!("{} on {}", gib(reserved_on(device)), place(&device.device)))
        .collect();
    (!held.is_empty()).then(|| {
        Reason::new(
            ReasonCode::ReservedByOtherSlots,
            format!(
                "Planned beside the other slots of the plan, which hold {}: that much less was \
                 there to plan with.",
                held.join(" and ")
            ),
        )
    })
}

/// A device's plan with the model's working set added to it (D-F06-67).
fn with_working_set(device: &mut DeviceMemory, budget: &DeviceBudget, bytes: u64) {
    device.working_set_bytes = Some(bytes);
    device.planned_bytes = device.planned_bytes.saturating_add(bytes);
    device.spare_bytes = budget
        .available_bytes()
        .saturating_sub(device.planned_bytes);
}

/// A model's working set, sized for one plan (spec F06, D-F06-67): the sum, and each term with
/// what it rests on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingSetPlan {
    /// The terms together, in bytes.
    pub bytes: u64,
    /// Each term.
    pub evidence: Vec<WorkingSetEvidence>,
}

impl WorkingSetPlan {
    /// The note a plan carries when part of its working set is a proposal (D-F06-67).
    fn proposed(&self, devices: &[DeviceMemory]) -> Option<Reason> {
        let proposed: Vec<&WorkingSetEvidence> = self
            .evidence
            .iter()
            .filter(|term| term.basis == BufferBasis::Proposal)
            .collect();
        let first = proposed.first()?;
        let part = proposed
            .iter()
            .map(|term| term.bytes)
            .fold(0, u64::saturating_add);
        let said: Vec<String> = proposed
            .iter()
            .map(|term| match &term.note {
                Some(note) => format!("of `{}`: {note}", term.term),
                None => format!("nothing of `{}`.", term.term),
            })
            .collect();
        Some(Reason::new(
            ReasonCode::WorkingSetIsAProposal,
            format!(
                "Of the {} set aside for the working set of `{}` on {}, {} is a proposal: no \
                 measurement stands behind it. The knowledge base says {}",
                gib(self.bytes),
                first.model.as_str(),
                devices
                    .first()
                    .map_or("the best device", |device| place(&device.device)),
                gib(part),
                said.join(" And ")
            ),
        ))
    }
}

/// What a model holds beyond its weights and its engine's buffers, from its entry's
/// `serving.working_set` (spec F06, D-F06-67): a size, or a size per pixel times the plan's
/// pixels, and its frames for `video`. What was observed of the model on this engine replaces
/// the terms that are proposals (D-F06-72).
///
/// # Errors
///
/// `SERVING_NOT_STATED` when the entry states no `serving`; `WORKING_SET_UNKNOWN`, naming the
/// term, when one cannot be sized: a size per pixel with no pixels (or, for video, no frames), a
/// shape this build does not know, both shapes or neither, a member it does not read.
pub fn working_set(
    entry: &ModelEntry,
    slot: Slot,
    observed: Option<&WorkingSetCalibration>,
) -> Result<WorkingSetPlan, Reason> {
    let Some(serving) = &entry.serving else {
        return Err(Reason::new(
            ReasonCode::ServingNotStated,
            format!(
                "The entry of `{}` states no `serving`, so what a `{slot}` model holds beyond its \
                 file is not known, and a plan of its file alone would be a plan for less than \
                 the engine holds.",
                entry.id
            ),
        ));
    };
    let model = KbRef::from(entry.id.as_str());
    let pixels = serving.pixels.or_else(|| {
        serving
            .width
            .zip(serving.height)
            .and_then(|(width, height)| width.checked_mul(height))
    });
    let mut evidence = Vec::new();
    let has_proposal = serving
        .working_set
        .iter()
        .any(|term| term.basis == BufferBasis::Proposal);
    // A clip's terms per pixel are per pixel of every frame.
    let clip = slot == Slot::Video;
    for term in &serving.working_set {
        if observed.is_some() && term.basis == BufferBasis::Proposal {
            continue;
        }
        let bytes = term_bytes(term, pixels, (clip, serving.frames)).map_err(|why| {
            Reason::new(
                ReasonCode::WorkingSetUnknown,
                format!(
                    "The working set of `{}` cannot be sized: its term `{}` {why}.",
                    entry.id, term.id
                ),
            )
        })?;
        evidence.push(WorkingSetEvidence {
            model: model.clone(),
            term: term.id.clone(),
            bytes,
            basis: term.basis,
            note: term.note.clone(),
        });
    }
    if let Some(seen) = observed.filter(|_| has_proposal) {
        evidence.push(WorkingSetEvidence {
            model,
            term: "observed".to_owned(),
            bytes: seen.bytes,
            basis: BufferBasis::Measured,
            note: Some(format!(
                "Observed on this machine: what the model held beyond its weights, its engine's \
                 buffers and the published terms, the largest of {} recorded load(s). It \
                 replaces the knowledge base's proposal.",
                seen.observations.len()
            )),
        });
    }
    Ok(WorkingSetPlan {
        bytes: evidence
            .iter()
            .map(|term| term.bytes)
            .fold(0, u64::saturating_add),
        evidence,
    })
}

/// One working-set term in bytes, or why it has no size (D-F06-67): a size, or a size per pixel
/// times `pixels` and, for a clip, its `frames`.
fn term_bytes(
    term: &fire_types::kb::WorkingSetTerm,
    pixels: Option<u64>,
    (clip, frames): (bool, Option<u64>),
) -> Result<u64, String> {
    if let Some(unread) = term.extra.keys().next() {
        return Err(format!("carries `{unread}`, which this Fire does not read"));
    }
    match (term.gib, term.bytes_per_pixel) {
        (Some(gib), None) => whole_bytes(gib * BYTES_PER_GIB)
            .ok_or_else(|| "states a size that is not a number of bytes".to_owned()),
        (None, Some(per_pixel)) => {
            let pixels =
                pixels.ok_or("is a size per pixel, and the entry states no `serving.pixels`")?;
            let frames = if clip {
                frames.ok_or(
                    "is a size per pixel of a clip, and the entry states no `serving.frames`",
                )?
            } else {
                1
            };
            // Pixels and frames are counts far below where a float loses a whole number.
            #[allow(clippy::cast_precision_loss)]
            let count = pixels as f64 * frames as f64;
            whole_bytes(per_pixel * count)
                .ok_or_else(|| "states a size per pixel that is not a number of bytes".to_owned())
        }
        _ => Err("is not exactly one of a size and a size per pixel".to_owned()),
    }
}

/// Plans a model that holds its weights, its engine's buffers and a working set, on the best
/// device and whole (spec F06, D-F06-67): `stt`, `tts`, `image`, `video`. The model has no
/// context; its layers are stated where its entry states its architecture.
///
/// # Errors
///
/// The engine's buffers cannot be sized; there is no budget; it does not fit whole on the best
/// device, with the figures and the sentence that only text is split.
pub fn plan_held(
    entry: &ModelEntry,
    weights_bytes: u64,
    buffers: &EngineBuffers<'_>,
    budgets: &Budgets,
    working: &WorkingSetPlan,
) -> Result<MemoryPlan, Vec<Reason>> {
    let sizing = entry.architecture.as_ref().map_or(
        Sizing {
            slot: Some(entry.slot),
            vocab: None,
            snapshot: None,
            sliding: None,
            sequences: 1,
        },
        |architecture| Sizing {
            slot: Some(entry.slot),
            ..Sizing::of(architecture, 1)
        },
    );
    let evidence = match buffers {
        EngineBuffers::NotStated => None,
        EngineBuffers::Stated(engine) => {
            Some(size(engine, &entry.id, &sizing).map_err(|reason| vec![reason])?)
        }
        EngineBuffers::Unreadable(reason) => return Err(vec![reason.clone()]),
    };
    let best = budgets
        .best
        .as_ref()
        .map_err(|reason| vec![reason.clone()])?;
    let buffers_bytes = evidence.as_ref().map(|terms| {
        terms
            .iter()
            .map(|term| term.bytes)
            .fold(0, u64::saturating_add)
    });
    let needed = weights_bytes
        .saturating_add(buffers_bytes.unwrap_or_default())
        .saturating_add(working.bytes);
    if needed > best.available_bytes() {
        let short = needed.saturating_sub(best.available_bytes());
        return Err(vec![Reason::new(
            ReasonCode::DoesNotFit,
            format!(
                "`{}` needs {} (weights {}{}, its working set {}), and {} allows {} ({} less a \
                 margin of {}{}): it is short by {} ({short} B).{}",
                entry.id,
                gib(needed),
                gib(weights_bytes),
                buffers_bytes
                    .map(|bytes| format!(", the engine's buffers {}", gib(bytes)))
                    .unwrap_or_default(),
                gib(working.bytes),
                place(&best.device),
                gib(best.available_bytes()),
                gib(best.budget_bytes),
                gib(best.headroom_bytes),
                held_by_others(best),
                gib(short),
                only_text_is_split(),
            ),
        )]);
    }
    let mut placed = device(best, weights_bytes, 0, 0, buffers_bytes);
    with_working_set(&mut placed, best, working.bytes);
    let devices = vec![placed];
    let evidence = evidence.unwrap_or_default();
    let mut notes = Vec::new();
    if buffers_bytes.is_none() {
        notes.push(Reason::new(
            ReasonCode::BuffersNotStated,
            format!(
                "This release states no size for an engine's compute buffers, so none is \
                 planned: the margin kept free ({} for {}) is the only allowance for them.",
                gib(best.headroom_bytes),
                place(&best.device)
            ),
        ));
    }
    if let Some(proposed) = proposed_terms(&evidence, buffers_bytes, &devices) {
        notes.push(proposed);
    }
    notes.extend(working.proposed(&devices));
    notes.extend(reserved_note(&devices));
    let layers = entry
        .architecture
        .as_ref()
        .map(|architecture| architecture.layers);
    Ok(MemoryPlan {
        placement: PlacementKind::Full,
        context: None,
        context_native: entry.context.map(|context| context.native),
        layers,
        layers_on_best_device: layers,
        // One request at a time: the working set is sized for one image, clip or answer
        // (D-F06-67), and an engine that served two at once would hold it twice (D-F06-82).
        sequences: Some(SEQUENCES_PLANNED),
        total_bytes: devices
            .iter()
            .map(|device| device.planned_bytes)
            .fold(0, u64::saturating_add),
        devices,
        buffers: evidence,
        notes,
        working_set: working.evidence.clone(),
    })
}

/// `bytes` divided between the layers on the card and the rest: the card's part rounded up, the
/// other part what is left, so the two always add up to the whole.
fn share(bytes: u64, on_card: u32, layers: u32) -> (u64, u64) {
    let numerator = u128::from(bytes) * u128::from(on_card);
    let card = numerator.div_ceil(u128::from(layers));
    // The card's part cannot exceed the whole, because `on_card` is at most `layers`.
    let card = u64::try_from(card).unwrap_or(bytes).min(bytes);
    (card, bytes - card)
}

/// The memory planned on one device.
fn device(
    budget: &DeviceBudget,
    weights: u64,
    kv: u64,
    state: u64,
    buffers: Option<u64>,
) -> DeviceMemory {
    let planned = weights
        .saturating_add(kv)
        .saturating_add(state)
        .saturating_add(buffers.unwrap_or_default());
    DeviceMemory {
        device: budget.device.clone(),
        pool: budget.pool,
        budget_bytes: budget.budget_bytes,
        headroom_bytes: budget.headroom_bytes,
        weights_bytes: weights,
        kv_bytes: kv,
        state_bytes: state,
        buffers_bytes: buffers,
        working_set_bytes: None,
        planned_bytes: planned,
        spare_bytes: budget.available_bytes().saturating_sub(planned),
        fill: None,
        floor: budget.floor,
    }
}

/// How full each device of a plan is (spec F06, D-F06-94): what is held there — everything the
/// plan places and what the slots planned before it hold — over the memory a model may use, the
/// budget less its margin; and the first of the release's `fill_labels` that share is below.
///
/// The label changes nothing that is compared: the usable memory is already what is left after
/// the class rule's and the policy's margins. A release that states no labels gives a share and
/// no label; a device with no usable memory gives neither.
pub fn label_fill(plan: &mut MemoryPlan, thresholds: Option<&ThresholdsPolicy>) {
    for device in &mut plan.devices {
        let usable = device.usable_bytes();
        device.fill = (usable > 0).then(|| {
            // Byte counts far below where a double stops holding them exactly enough for a
            // share that is compared with a bound to two places.
            #[allow(clippy::cast_precision_loss)]
            let share = device.held_bytes() as f64 / usable as f64;
            DeviceFill {
                share,
                label: thresholds
                    .and_then(|policy| policy.fill_label(share))
                    .map(str::to_owned),
            }
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::budget::budgets;
    use crate::budget::tests::{NVIDIA_SERVER, THIS_MACHINE, machine, rules, thresholds};
    use fire_kb::profile_facts;
    use fire_store::catalog;
    use fire_types::kb::{ArtifactsIndex, IntentsPolicy, ModelsIndex, PolicyIndex};
    use fire_types::{Catalog, Intent, RAM_DEVICE};

    /// A real release's catalog: ten text models, their files and their pins.
    pub(crate) fn real_catalog() -> Catalog {
        let models: ModelsIndex = serde_json::from_str(include_str!(
            "../../fire-types/tests/kb/edge-43/index/models.json"
        ))
        .unwrap();
        let artifacts: ArtifactsIndex = serde_json::from_str(include_str!(
            "../../fire-types/tests/kb/edge-43/index/artifacts.json"
        ))
        .unwrap();
        catalog(&models, &artifacts.items)
    }

    pub(crate) fn intents() -> IntentsPolicy {
        let index: PolicyIndex = serde_json::from_str(include_str!(
            "../../fire-types/tests/kb/edge-43/index/policy.json"
        ))
        .unwrap();
        IntentsPolicy::from_open(index.intents.as_ref().unwrap()).unwrap()
    }

    fn group(kind: AttentionKind, layers: u32) -> AttentionGroup {
        AttentionGroup {
            kind,
            layers,
            kv_heads: None,
            head_dim: None,
            window: None,
            state_bytes_per_seq: None,
        }
    }

    fn with_heads(mut group: AttentionGroup, heads: u32, width: u32) -> AttentionGroup {
        group.kv_heads = Some(heads);
        group.head_dim = Some(width);
        group
    }

    fn architecture(attention: Vec<AttentionGroup>) -> ModelArchitecture {
        ModelArchitecture {
            layers: attention.iter().map(|group| group.layers).sum(),
            vocab: None,
            attention,
            expert_layers: None,
            kv_bytes_per_token_f16: None,
        }
    }

    #[test]
    fn the_cache_is_summed_per_group_and_a_window_caps_its_group() {
        let mut sliding = with_heads(group(AttentionKind::Sliding, 5), 3, 7);
        sliding.window = Some(100);
        let mut linear = group(AttentionKind::Linear, 11);
        linear.state_bytes_per_seq = Some(1_000);
        let model = architecture(vec![
            with_heads(group(AttentionKind::Full, 4), 3, 7),
            sliding,
            linear,
        ]);
        // Per token and layer: a key and a value of 3 heads by 7, two bytes each.
        let per_layer = KV_TENSORS * 3 * 7 * F16_BYTES;

        // Below the window both groups grow with the context.
        assert_eq!(kv_bytes(&model, 40), Some((4 + 5) * per_layer * 40));
        // Above it the sliding group has stopped at its window and only the full group grows.
        assert_eq!(
            kv_bytes(&model, 5_000),
            Some(4 * per_layer * 5_000 + 5 * per_layer * 100)
        );
        // The all-layer figure, which this is never: twenty layers times the context.
        assert!(kv_bytes(&model, 5_000).unwrap() < 20 * per_layer * 5_000);
        // The linear group adds nothing per token; its state is counted once, for the group.
        assert_eq!(state_bytes(&model), 1_000);
    }

    #[test]
    fn a_stated_figure_wins_where_no_group_slides_and_backs_up_a_group_with_no_heads() {
        let mut stated = architecture(vec![with_heads(group(AttentionKind::Full, 4), 3, 7)]);
        stated.kv_bytes_per_token_f16 = Some(999);
        assert_eq!(kv_bytes(&stated, 10), Some(9_990), "the confirmed figure");

        // With a sliding group a per-token figure cannot say where the window stops, so the
        // groups are summed.
        let mut sliding = with_heads(group(AttentionKind::Sliding, 1), 1, 1);
        sliding.window = Some(2);
        let mut windowed = architecture(vec![sliding.clone()]);
        windowed.kv_bytes_per_token_f16 = Some(999);
        assert_eq!(kv_bytes(&windowed, 10), Some(KV_TENSORS * F16_BYTES * 2));

        // A group that does not say its heads: the stated figure for the whole context, which
        // over-counts. With no stated figure either, the cache cannot be sized.
        let mut headless = architecture(vec![sliding, group(AttentionKind::Full, 2)]);
        headless.kv_bytes_per_token_f16 = Some(999);
        assert_eq!(kv_bytes(&headless, 10), Some(9_990));
        headless.kv_bytes_per_token_f16 = None;
        assert_eq!(kv_bytes(&headless, 10), None);
    }

    #[test]
    fn every_model_of_the_real_catalog_has_a_cache_that_can_be_sized() {
        let catalog = real_catalog();
        assert!(catalog.entries.len() >= 10);
        for entry in &catalog.entries {
            let architecture = entry.model.architecture.as_ref().unwrap();
            let native = entry.model.context.unwrap().native;
            let cache = kv_bytes(architecture, native).unwrap();
            // The naive figure: every layer keeps a full cache with the widest group's heads.
            let widest = architecture
                .attention
                .iter()
                .filter_map(|group| Some(u64::from(group.kv_heads?) * u64::from(group.head_dim?)))
                .max()
                .unwrap();
            let all_layers =
                u64::from(architecture.layers) * KV_TENSORS * widest * F16_BYTES * native;
            assert!(
                cache < all_layers,
                "{}: the per-group sum must be under the all-layer figure",
                entry.model.id
            );
            // The groups account for every layer of the model.
            let grouped: u32 = architecture
                .attention
                .iter()
                .map(|group| group.layers)
                .sum();
            assert_eq!(grouped, architecture.layers, "{}", entry.model.id);
        }
    }

    #[test]
    fn on_this_machine_a_file_that_fits_is_placed_whole_in_main_memory() {
        let profile = machine(THIS_MACHINE);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let best = found.best.clone().unwrap();
        let min_context = intents().intent(Intent::Balanced).unwrap().min_context;
        let step = min_context.unwrap();

        let catalog = real_catalog();
        let mut placed = 0;
        for entry in &catalog.entries {
            for file in &entry.artifacts {
                let weights = file.bytes.unwrap();
                let Ok(plan) = plan_memory(
                    &entry.model,
                    weights,
                    &EngineBuffers::NotStated,
                    &found,
                    min_context,
                ) else {
                    continue;
                };
                placed += 1;
                assert_eq!(plan.placement, PlacementKind::Full);
                assert_eq!(plan.devices.len(), 1);
                let device = &plan.devices[0];
                assert_eq!(device.device, RAM_DEVICE);
                assert_eq!(device.weights_bytes, weights, "the file's own size");
                assert_eq!(device.budget_bytes, best.budget_bytes);
                assert_eq!(device.headroom_bytes, best.headroom_bytes);
                assert_eq!(device.buffers_bytes, None);
                assert!(device.planned_bytes + device.headroom_bytes <= device.budget_bytes);
                assert_eq!(
                    device.spare_bytes,
                    best.available_bytes() - device.planned_bytes
                );
                // The context is a whole multiple of the working context, or the native length.
                let native = entry.model.context.unwrap().native;
                assert!(plan.context.unwrap() >= step && plan.context.unwrap() <= native);
                assert!(plan.context.unwrap() % step == 0 || plan.context.unwrap() == native);
                // And it is the largest such: one more step would not fit.
                if plan.context.unwrap() < native {
                    let architecture = entry.model.architecture.as_ref().unwrap();
                    let more = weights
                        + state_bytes(architecture)
                        + kv_bytes(architecture, plan.context.unwrap() + step).unwrap();
                    assert!(more > best.available_bytes(), "{}", file.artifact);
                }
                assert!(
                    plan.notes
                        .iter()
                        .any(|note| note.code == ReasonCode::BuffersNotStated)
                );
            }
        }
        assert!(
            placed > 0,
            "something in the real catalog fits this machine"
        );
    }

    #[test]
    fn one_byte_too_many_at_the_working_context_does_not_fit() {
        let profile = machine(THIS_MACHINE);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let room = found.best.clone().unwrap().available_bytes();
        let min_context = intents().intent(Intent::Balanced).unwrap().min_context;

        let catalog = real_catalog();
        let entry = &catalog.entries[0].model;
        let architecture = entry.architecture.as_ref().unwrap();
        let fixed =
            state_bytes(architecture) + kv_bytes(architecture, min_context.unwrap()).unwrap();

        // A file that exactly fills what is left fits, at exactly the working context.
        let exact = room - fixed;
        let plan =
            plan_memory(entry, exact, &EngineBuffers::NotStated, &found, min_context).unwrap();
        assert_eq!(plan.context.unwrap(), min_context.unwrap());
        assert_eq!(plan.devices[0].spare_bytes, 0);

        // One byte more does not, and the sentence says by how much.
        let reasons = plan_memory(
            entry,
            exact + 1,
            &EngineBuffers::NotStated,
            &found,
            min_context,
        )
        .unwrap_err();
        assert_eq!(reasons.len(), 1);
        assert_eq!(reasons[0].code, ReasonCode::DoesNotFit);
        assert!(reasons[0].detail.contains("(1 B)"), "{}", reasons[0].detail);
    }

    #[test]
    fn beside_a_card_a_file_too_large_for_it_is_split_by_layers() {
        let profile = machine(NVIDIA_SERVER);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let card = found.best.clone().unwrap();
        let beside = found.beside.clone().unwrap().unwrap();
        let min_context = intents().intent(Intent::Balanced).unwrap().min_context;

        let catalog = real_catalog();
        let entry = &catalog.entries[0].model;
        let layers = entry.architecture.as_ref().unwrap().layers;

        // A file half as large again as the card allows: too large for the card alone.
        let weights = card.available_bytes() + card.available_bytes() / 2;
        assert!(
            weights < card.available_bytes() + beside.available_bytes(),
            "this recorded machine has the main memory to take the rest"
        );
        let plan = plan_memory(
            entry,
            weights,
            &EngineBuffers::NotStated,
            &found,
            min_context,
        )
        .unwrap();
        assert_eq!(plan.placement, PlacementKind::PartialOffload);
        assert!(
            plan.layers_on_best_device.unwrap() >= 1
                && plan.layers_on_best_device.unwrap() < layers
        );
        assert_eq!(plan.layers.unwrap(), layers);

        let [on_card, in_ram] = plan.devices.as_slice() else {
            panic!("a split has two devices");
        };
        assert_eq!(on_card.device, card.device);
        assert_eq!(in_ram.device, RAM_DEVICE);
        // Nothing is lost or counted twice in the split.
        assert_eq!(on_card.weights_bytes + in_ram.weights_bytes, weights);
        // Neither device is over its budget less its margin.
        for device in &plan.devices {
            assert!(device.planned_bytes + device.headroom_bytes <= device.budget_bytes);
        }
        // One more layer on the card would not have fitted at the working context.
        let more = plan.layers_on_best_device.unwrap() + 1;
        if more < layers {
            let architecture = entry.architecture.as_ref().unwrap();
            let (card_weights, _) = share(weights, more, layers);
            let (card_kv, _) = share(
                kv_bytes(architecture, min_context.unwrap()).unwrap(),
                more,
                layers,
            );
            assert!(card_weights + card_kv + state_bytes(architecture) > card.available_bytes());
        }
        assert_eq!(
            plan.total_bytes,
            on_card.planned_bytes + in_ram.planned_bytes
        );
    }

    /// The first engine of the first release that states its buffers, and those buffers.
    fn stated_engine() -> fire_types::kb::EngineEntry {
        use crate::buffers::tests::{articles_with_buffers, engine_ids};
        let articles = articles_with_buffers();
        let engines = crate::buffers::Engines::of(&articles);
        let id = engine_ids(&articles).remove(0);
        match engines.buffers(&id) {
            EngineBuffers::Stated(engine) => engine.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_engines_buffers_are_planned_on_the_device_and_the_plan_says_what_they_rest_on() {
        let engine = stated_engine();
        let stated = EngineBuffers::Stated(&engine);
        let profile = machine(THIS_MACHINE);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let best = found.best.clone().unwrap();
        let min_context = intents().intent(Intent::Balanced).unwrap().min_context;
        let step = min_context.unwrap();

        let catalog = real_catalog();
        let (mut placed, mut placed_without) = (0, 0);
        for entry in &catalog.entries {
            let architecture = entry.model.architecture.as_ref().unwrap();
            // What the article's terms come to for this model, worked out from the article.
            let terms = size(&engine, &entry.model.id, &Sizing::of(architecture, 1)).unwrap();
            let buffers: u64 = terms.iter().map(|term| term.bytes).sum();
            assert_ne!(buffers, 0);

            for file in &entry.artifacts {
                let weights = file.bytes.unwrap();
                let without = plan_memory(
                    &entry.model,
                    weights,
                    &EngineBuffers::NotStated,
                    &found,
                    min_context,
                );
                placed_without += usize::from(without.is_ok());
                let Ok(plan) = plan_memory(&entry.model, weights, &stated, &found, min_context)
                else {
                    continue;
                };
                placed += 1;
                let device = &plan.devices[0];
                // The buffers are the article's sum, and they are part of what is planned.
                assert_eq!(device.buffers_bytes, Some(buffers));
                assert_eq!(
                    device.planned_bytes,
                    device.weights_bytes + device.kv_bytes + device.state_bytes + buffers
                );
                assert!(device.planned_bytes + device.headroom_bytes <= device.budget_bytes);
                assert_eq!(
                    device.spare_bytes,
                    best.available_bytes() - device.planned_bytes
                );
                // The plan carries each term with what it rests on.
                assert_eq!(plan.buffers, terms);
                // It no longer says the release states none, and it says which part is a
                // proposal, how much that is and what the knowledge base says of it.
                assert!(
                    !plan
                        .notes
                        .iter()
                        .any(|note| note.code == ReasonCode::BuffersNotStated)
                );
                let proposal = plan
                    .notes
                    .iter()
                    .find(|note| note.code == ReasonCode::BuffersAreAProposal)
                    .expect("this release's buffers rest partly on a proposal");
                for term in &terms {
                    if term.basis == BufferBasis::Proposal {
                        assert!(proposal.detail.contains(&gib(term.bytes)));
                        assert!(proposal.detail.contains(term.note.as_deref().unwrap()));
                    }
                }
                assert!(proposal.detail.contains(&engine.id));
                assert!(proposal.detail.contains("main memory"));

                // Whatever fits with the buffers fitted without them, at no shorter a context.
                let without = without.expect("a file that fits with buffers fits without");
                assert!(plan.context.unwrap() <= without.context.unwrap());
                // The context is still the largest that fits: one more step would not.
                let native = entry.model.context.unwrap().native;
                if plan.context.unwrap() < native {
                    let more = weights
                        + state_bytes(architecture)
                        + buffers
                        + kv_bytes(architecture, plan.context.unwrap() + step).unwrap();
                    assert!(more > best.available_bytes(), "{}", file.artifact);
                }
            }
        }
        assert!(placed > 0, "something still fits this machine");
        assert!(placed <= placed_without);
    }

    #[test]
    fn a_file_that_fitted_by_less_than_the_buffers_no_longer_fits_and_says_by_how_much() {
        let engine = stated_engine();
        let stated = EngineBuffers::Stated(&engine);
        let profile = machine(THIS_MACHINE);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let room = found.best.clone().unwrap().available_bytes();
        let min_context = intents().intent(Intent::Balanced).unwrap().min_context;

        let catalog = real_catalog();
        let entry = &catalog.entries[0].model;
        let architecture = entry.architecture.as_ref().unwrap();
        let buffers: u64 = size(&engine, &entry.id, &Sizing::of(architecture, 1))
            .unwrap()
            .iter()
            .map(|term| term.bytes)
            .sum();
        let fixed =
            state_bytes(architecture) + kv_bytes(architecture, min_context.unwrap()).unwrap();

        // A file that exactly fills what is left once the buffers are set aside fits, with
        // nothing to spare, at exactly the working context.
        let exact = room - fixed - buffers;
        let plan = plan_memory(entry, exact, &stated, &found, min_context).unwrap();
        assert_eq!(plan.context.unwrap(), min_context.unwrap());
        assert_eq!(plan.devices[0].spare_bytes, 0);
        assert_eq!(plan.devices[0].buffers_bytes, Some(buffers));

        // One byte more does not: the sentence names the buffers among what it needs.
        let reasons = plan_memory(entry, exact + 1, &stated, &found, min_context).unwrap_err();
        assert_eq!(reasons.len(), 1);
        assert_eq!(reasons[0].code, ReasonCode::DoesNotFit);
        assert!(reasons[0].detail.contains("(1 B)"), "{}", reasons[0].detail);
        assert!(
            reasons[0]
                .detail
                .contains(&format!("the engine's buffers {}", gib(buffers))),
            "{}",
            reasons[0].detail
        );

        // The same file fitted while the release stated no buffers: it is the buffers, and
        // nothing else, that it no longer has room for.
        let before = plan_memory(
            entry,
            exact + 1,
            &EngineBuffers::NotStated,
            &found,
            min_context,
        )
        .unwrap();
        assert_eq!(before.devices[0].buffers_bytes, None);
        // What it gave back went to the context, never past the budget.
        assert!(before.context.unwrap() >= min_context.unwrap());
        assert!(before.devices[0].spare_bytes < buffers);
    }

    #[test]
    fn in_a_split_the_buffers_are_planned_once_on_the_card() {
        let engine = stated_engine();
        let stated = EngineBuffers::Stated(&engine);
        let profile = machine(NVIDIA_SERVER);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let card = found.best.clone().unwrap();
        let min_context = intents().intent(Intent::Balanced).unwrap().min_context;

        let catalog = real_catalog();
        let entry = &catalog.entries[0].model;
        let architecture = entry.architecture.as_ref().unwrap();
        let layers = architecture.layers;
        let buffers: u64 = size(&engine, &entry.id, &Sizing::of(architecture, 1))
            .unwrap()
            .iter()
            .map(|term| term.bytes)
            .sum();

        let weights = card.available_bytes() + card.available_bytes() / 2;
        let plan = plan_memory(entry, weights, &stated, &found, min_context).unwrap();
        assert_eq!(plan.placement, PlacementKind::PartialOffload);
        let [on_card, in_ram] = plan.devices.as_slice() else {
            panic!("a split has two devices");
        };
        // Once, on the best device; the other device says nought, not nothing.
        assert_eq!(on_card.buffers_bytes, Some(buffers));
        assert_eq!(in_ram.buffers_bytes, Some(0));
        assert_eq!(
            on_card.planned_bytes,
            on_card.weights_bytes + on_card.kv_bytes + on_card.state_bytes + buffers
        );
        assert_eq!(in_ram.planned_bytes, in_ram.weights_bytes + in_ram.kv_bytes);
        for device in &plan.devices {
            assert!(device.planned_bytes + device.headroom_bytes <= device.budget_bytes);
        }
        assert_eq!(on_card.weights_bytes + in_ram.weights_bytes, weights);
        assert_eq!(
            plan.total_bytes,
            on_card.planned_bytes + in_ram.planned_bytes
        );
        // One more layer on the card would not have fitted with the buffers beside it.
        let more = plan.layers_on_best_device.unwrap() + 1;
        if more < layers {
            let (card_weights, _) = share(weights, more, layers);
            let (card_kv, _) = share(
                kv_bytes(architecture, min_context.unwrap()).unwrap(),
                more,
                layers,
            );
            assert!(
                card_weights + card_kv + state_bytes(architecture) + buffers
                    > card.available_bytes()
            );
        }
        // And the same file without buffers keeps at least as many layers on the card.
        let without = plan_memory(
            entry,
            weights,
            &EngineBuffers::NotStated,
            &found,
            min_context,
        )
        .unwrap();
        assert!(without.layers_on_best_device.unwrap() >= plan.layers_on_best_device.unwrap());
        assert_eq!(without.devices[1].buffers_bytes, None);
    }

    #[test]
    fn buffers_that_cannot_be_sized_keep_the_file_out_with_their_own_code() {
        let engine = stated_engine();
        let profile = machine(THIS_MACHINE);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let min_context = intents().intent(Intent::Balanced).unwrap().min_context;
        let catalog = real_catalog();
        let weights = 1;

        // The model entry with its vocabulary taken away, in memory: a term of this engine is a
        // size per vocabulary entry, so the sum has no value and nothing is planned.
        let mut entry = catalog.entries[0].model.clone();
        entry.architecture.as_mut().unwrap().vocab = None;
        let reasons = plan_memory(
            &entry,
            weights,
            &EngineBuffers::Stated(&engine),
            &found,
            min_context,
        )
        .unwrap_err();
        assert_eq!(reasons.len(), 1);
        assert_eq!(reasons[0].code, ReasonCode::BuffersUnknown);
        assert!(
            reasons[0].detail.contains(&entry.id),
            "{}",
            reasons[0].detail
        );
        // The same entry plans as before under a release whose engine states no buffers.
        assert!(
            plan_memory(
                &entry,
                weights,
                &EngineBuffers::NotStated,
                &found,
                min_context
            )
            .is_ok()
        );

        // An engine article this Fire cannot read: its reason is the candidate's reason.
        let unreadable = EngineBuffers::Unreadable(Reason::new(
            ReasonCode::BuffersUnknown,
            "The article does not fit the shape.",
        ));
        let reasons = plan_memory(
            &catalog.entries[0].model,
            weights,
            &unreadable,
            &found,
            min_context,
        )
        .unwrap_err();
        assert_eq!(reasons[0].code, ReasonCode::BuffersUnknown);
    }

    #[test]
    fn a_split_shares_bytes_without_losing_one() {
        assert_eq!(share(10, 1, 3), (4, 6), "the card's part is rounded up");
        assert_eq!(share(10, 3, 3), (10, 0));
        assert_eq!(share(0, 1, 3), (0, 0));
        assert_eq!(share(u64::MAX, 1, 2).0 + share(u64::MAX, 1, 2).1, u64::MAX);
    }

    #[test]
    fn what_is_missing_is_said_with_its_own_code() {
        let profile = machine(THIS_MACHINE);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let catalog = real_catalog();
        let real = &catalog.entries[0].model;
        let code = |entry: &ModelEntry, budgets: &Budgets, min: Option<u64>| {
            plan_memory(entry, 1, &EngineBuffers::NotStated, budgets, min).unwrap_err()[0].code
        };

        let mut no_layers = real.clone();
        no_layers.architecture = None;
        assert_eq!(
            code(&no_layers, &found, None),
            ReasonCode::PlanningFieldsMissing
        );

        let mut no_heads = real.clone();
        for group in &mut no_heads.architecture.as_mut().unwrap().attention {
            group.kv_heads = None;
        }
        assert_eq!(
            code(&no_heads, &found, None),
            ReasonCode::ContextCacheUnknown
        );

        let native = real.context.unwrap().native;
        assert_eq!(
            code(real, &found, Some(native + 1)),
            ReasonCode::NativeContextBelowIntentMinimum
        );

        let no_margin = budgets(&rules(), &facts, None);
        assert_eq!(code(real, &no_margin, None), ReasonCode::HeadroomNotStated);
    }

    #[test]
    fn with_no_working_context_the_context_is_the_largest_that_fits_to_the_token() {
        let profile = machine(THIS_MACHINE);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let room = found.best.clone().unwrap().available_bytes();
        let catalog = real_catalog();
        let entry = &catalog.entries[0].model;
        let architecture = entry.architecture.as_ref().unwrap();

        // Leave room for a context that is not a round number.
        let wanted = 12_345;
        let weights = room - state_bytes(architecture) - kv_bytes(architecture, wanted).unwrap();
        let plan = plan_memory(entry, weights, &EngineBuffers::NotStated, &found, None).unwrap();
        assert!(plan.context.unwrap() >= wanted);
        assert!(
            weights
                + state_bytes(architecture)
                + kv_bytes(architecture, plan.context.unwrap()).unwrap()
                <= room
        );
        if plan.context.unwrap() < entry.context.unwrap().native {
            assert!(
                weights
                    + state_bytes(architecture)
                    + kv_bytes(architecture, plan.context.unwrap() + 1).unwrap()
                    > room
            );
        }
    }

    /// Release 75's catalog and articles: its engine counts copies of what a sequence cannot cut
    /// back. Both as the knowledge base's compiler wrote them.
    fn release_75() -> (Catalog, Vec<fire_types::kb::ArticleEntry>) {
        let models: ModelsIndex = serde_json::from_str(include_str!(
            "../../fire-types/tests/kb/edge-75/index/models.json"
        ))
        .unwrap();
        let artifacts: ArtifactsIndex = serde_json::from_str(include_str!(
            "../../fire-types/tests/kb/edge-75/index/artifacts.json"
        ))
        .unwrap();
        let articles: fire_types::kb::ArticlesIndex = serde_json::from_str(include_str!(
            "../../fire-types/tests/kb/edge-75/index/articles.json"
        ))
        .unwrap();
        (catalog(&models, &artifacts.items), articles.items)
    }

    #[test]
    fn what_a_sequence_cannot_cut_back_is_one_copy_of_its_state_and_its_windows() {
        let mut sliding = with_heads(group(AttentionKind::Sliding, 5), 3, 7);
        sliding.window = Some(100);
        let mut linear = group(AttentionKind::Linear, 11);
        linear.state_bytes_per_seq = Some(1_000);
        let full = with_heads(group(AttentionKind::Full, 4), 3, 7);
        let per_layer = KV_TENSORS * 3 * 7 * F16_BYTES;

        // The state, and the window of every sliding layer; a full group adds nothing.
        let hybrid = architecture(vec![full.clone(), linear.clone()]);
        assert_eq!(snapshot_bytes(&hybrid), Some(1_000));
        let windowed = architecture(vec![full.clone(), sliding.clone(), linear]);
        assert_eq!(snapshot_bytes(&windowed), Some(1_000 + 5 * per_layer * 100));
        assert_eq!(snapshot_bytes(&architecture(vec![full.clone()])), Some(0));
        // A window that is not stated cannot be copied by size.
        let mut open = sliding;
        open.window = None;
        assert_eq!(snapshot_bytes(&architecture(vec![full, open])), None);
    }

    // One account of one rule, over two recorded machines; split, it would hide the rule.
    #[allow(clippy::too_many_lines)]
    #[test]
    fn copies_of_what_a_sequence_cannot_cut_back_grow_a_plan_by_exactly_that_many_states() {
        use crate::buffers::Engines;
        use crate::buffers::tests::engine_ids;

        let (catalog, articles) = release_75();
        let engines = Engines::of(&articles);
        // The engine whose article counts copies, and how many: found by its terms, never by
        // its name.
        let (engine, copies, term) = engine_ids(&articles)
            .iter()
            .find_map(|id| match engines.buffers(id) {
                EngineBuffers::Stated(engine) => engine.buffers.iter().find_map(|term| {
                    term.snapshots_per_sequence
                        .map(|copies| (engine.clone(), copies, term.id.clone()))
                }),
                _ => None,
            })
            .expect("release 75 states a term in copies");
        assert!(copies >= 1);
        // The same article without that term: what a plan was before it.
        let mut before = engine.clone();
        before
            .buffers
            .retain(|term| term.snapshots_per_sequence.is_none());
        assert_eq!(before.buffers.len() + 1, engine.buffers.len());

        let min_context = intents().intent(Intent::Balanced).unwrap().min_context;
        let (mut exact_linear, mut exact_sliding) = (0, 0);
        for recorded in [THIS_MACHINE, NVIDIA_SERVER] {
            let profile = machine(recorded);
            let facts = profile_facts(&profile);
            let found = budgets(&rules(), &facts, Some(&thresholds()));

            let plans = |model: &ModelEntry, weights: u64| {
                let with = plan_memory(
                    model,
                    weights,
                    &EngineBuffers::Stated(&engine),
                    &found,
                    min_context,
                );
                let without = plan_memory(
                    model,
                    weights,
                    &EngineBuffers::Stated(&before),
                    &found,
                    min_context,
                );
                (with, without)
            };

            for entry in &catalog.entries {
                let architecture = entry.model.architecture.as_ref().unwrap();
                let linear = architecture
                    .attention
                    .iter()
                    .any(|group| group.kind == AttentionKind::Linear);
                let windowed = architecture
                    .attention
                    .iter()
                    .any(|group| group.kind == AttentionKind::Sliding);
                let one = snapshot_bytes(architecture).expect("every model of the release");
                if linear && !windowed {
                    // A hybrid model: one copy is exactly its fixed state.
                    assert_eq!(one, state_bytes(architecture), "{}", entry.model.id);
                    assert_ne!(one, 0);
                }
                let added = copies * one;
                for file in &entry.artifacts {
                    let weights = file.bytes.unwrap();
                    let (Ok(with), Ok(without)) = plans(&entry.model, weights) else {
                        continue;
                    };
                    // The term is its own line of evidence, and the buffers grow by exactly it.
                    let evidence = with.buffers.iter().find(|line| line.term == term).unwrap();
                    assert_eq!(evidence.bytes, added, "{}", file.artifact);
                    assert_eq!(evidence.basis, BufferBasis::Proposal);
                    assert_eq!(
                        with.devices[0].buffers_bytes,
                        without.devices[0].buffers_bytes.map(|bytes| bytes + added)
                    );
                    if with.context == without.context {
                        // At the same context the whole plan grows by exactly the copies.
                        assert_eq!(with.total_bytes, without.total_bytes + added);
                        assert_eq!(with.devices[0].kv_bytes, without.devices[0].kv_bytes);
                        assert_eq!(with.devices[0].state_bytes, without.devices[0].state_bytes);
                        if windowed {
                            exact_sliding += 1;
                        } else {
                            exact_linear += 1;
                        }
                    } else {
                        // Or the context gives way first, as for any other term.
                        assert!(with.context < without.context, "{}", file.artifact);
                    }
                }
            }
            if recorded != THIS_MACHINE {
                continue;
            }

            // A model with full attention only: the same files, their layers all full. The
            // term is there and is nought, and the plan is the plan without it.
            let mut full_only = 0;
            for entry in &catalog.entries {
                let mut model = entry.model.clone();
                let architecture = model.architecture.as_mut().unwrap();
                let Some(full) = architecture
                    .attention
                    .iter()
                    .find(|group| group.kind == AttentionKind::Full)
                    .cloned()
                else {
                    continue;
                };
                architecture.attention = vec![AttentionGroup {
                    layers: architecture.layers,
                    ..full
                }];
                assert_eq!(snapshot_bytes(architecture), Some(0));
                for file in &entry.artifacts {
                    let (Ok(with), Ok(without)) = plans(&model, file.bytes.unwrap()) else {
                        continue;
                    };
                    let evidence = with.buffers.iter().find(|line| line.term == term).unwrap();
                    assert_eq!(evidence.bytes, 0);
                    assert_eq!(with.context, without.context);
                    assert_eq!(with.devices, without.devices);
                    assert_eq!(with.total_bytes, without.total_bytes);
                    full_only += 1;
                }
            }
            assert!(
                full_only > 0,
                "a model with full attention only was planned"
            );
        }
        assert!(
            exact_linear > 0,
            "a hybrid model was planned at the same context"
        );
        assert!(
            exact_sliding > 0,
            "a sliding-window model was planned at the same context"
        );
    }

    /// The release 75 engine whose article states a term per vocabulary entry, with a term in
    /// the fourth shape added in memory as the knowledge base would state it: 512 cells,
    /// rounded to 256 (D-F06-62). No release fixture states one yet.
    fn engine_with_the_sliding_term() -> (
        Catalog,
        fire_types::kb::EngineEntry,
        fire_types::kb::EngineEntry,
    ) {
        use crate::buffers::Engines;
        use crate::buffers::tests::engine_ids;

        let (catalog, articles) = release_75();
        let engines = Engines::of(&articles);
        let engine = engine_ids(&articles)
            .iter()
            .find_map(|id| match engines.buffers(id) {
                EngineBuffers::Stated(engine)
                    if engine
                        .buffers
                        .iter()
                        .any(|term| term.bytes_per_vocab_entry.is_some()) =>
                {
                    Some(engine.clone())
                }
                _ => None,
            })
            .expect("release 75 states a term per vocabulary entry");
        let mut with = engine.clone();
        with.buffers.push(fire_types::kb::BufferTerm {
            id: "sliding_batch".to_owned(),
            gib: None,
            bytes_per_vocab_entry: None,
            rows_per_sequence: None,
            snapshots_per_sequence: None,
            tokens_per_sliding_cache: Some(512),
            sliding_cache_multiple: Some(256),
            basis: BufferBasis::Published,
            rows: None,
            note: None,
            slots: None,
            extra: std::collections::BTreeMap::new(),
        });
        (catalog, engine, with)
    }

    #[test]
    fn the_cells_beyond_a_sliding_cache_grow_a_plan_by_exactly_the_batch_and_its_rounding() {
        // A-F06-38 through the planner, on a recorded card machine.
        let (catalog, engine, with) = engine_with_the_sliding_term();
        let profile = machine(NVIDIA_SERVER);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let min_context = intents().intent(Intent::Balanced).unwrap().min_context;

        let (mut sliding, mut none, mut exact) = (0, 0, 0);
        for entry in &catalog.entries {
            let architecture = entry.model.architecture.as_ref().unwrap();
            let caches = sliding_caches(architecture).expect("every model of the release");
            // Worked out here from the windows: the batch, the rounding, the cost a token.
            let added: u64 = caches
                .iter()
                .map(|cache| {
                    let held = cache.window + 512;
                    (held.div_ceil(256) * 256 - cache.window) * cache.bytes_per_token
                })
                .sum();
            for file in &entry.artifacts {
                let weights = file.bytes.unwrap();
                let plan = |engine: &fire_types::kb::EngineEntry| {
                    plan_memory(
                        &entry.model,
                        weights,
                        &EngineBuffers::Stated(engine),
                        &found,
                        min_context,
                    )
                };
                let (Ok(after), Ok(before)) = (plan(&with), plan(&engine)) else {
                    continue;
                };
                let evidence = after
                    .buffers
                    .iter()
                    .find(|line| line.term == "sliding_batch")
                    .unwrap();
                assert_eq!(evidence.bytes, added, "{}", file.artifact);
                assert_eq!(evidence.basis, BufferBasis::Published);
                if caches.is_empty() {
                    assert_eq!(after.devices, before.devices);
                    none += 1;
                    continue;
                }
                sliding += 1;
                assert_ne!(added, 0);
                if after.context.unwrap() == before.context.unwrap() {
                    assert_eq!(after.total_bytes, before.total_bytes + added);
                    assert_eq!(after.devices[0].kv_bytes, before.devices[0].kv_bytes);
                    exact += 1;
                } else {
                    assert!(
                        after.context.unwrap() < before.context.unwrap(),
                        "{}",
                        file.artifact
                    );
                }
            }
        }
        assert!(sliding > 0, "a sliding-window model was planned");
        assert!(exact > 0, "one at the same context");
        assert!(none > 0, "a model without sliding layers was planned");
    }

    #[test]
    fn every_sequence_has_its_output_row() {
        // A-F06-37 through the planner: at two sequences the term per vocabulary entry is twice
        // what it is at one, and the plan holds the second row on its best device.
        let (catalog, engine, _) = engine_with_the_sliding_term();
        let profile = machine(NVIDIA_SERVER);
        let facts = profile_facts(&profile);
        let found = budgets(&rules(), &facts, Some(&thresholds()));
        let min_context = intents().intent(Intent::Balanced).unwrap().min_context;
        let logits = engine
            .buffers
            .iter()
            .find(|term| term.bytes_per_vocab_entry.is_some())
            .unwrap();

        let mut compared = 0;
        for entry in &catalog.entries {
            let architecture = entry.model.architecture.as_ref().unwrap();
            let Some(vocab) = architecture.vocab else {
                continue;
            };
            let row =
                logits.bytes_per_vocab_entry.unwrap() * logits.rows_per_sequence.unwrap() * vocab;
            for file in &entry.artifacts {
                let plan = |sequences: u32| {
                    plan_memory_for(
                        &entry.model,
                        file.bytes.unwrap(),
                        &EngineBuffers::Stated(&engine),
                        &found,
                        min_context,
                        sequences,
                    )
                };
                let (Ok(one), Ok(two)) = (plan(1), plan(2)) else {
                    continue;
                };
                let term = |plan: &MemoryPlan| {
                    plan.buffers
                        .iter()
                        .find(|line| line.term == logits.id)
                        .unwrap()
                        .bytes
                };
                assert_eq!(term(&one), row, "{}", file.artifact);
                assert_eq!(term(&two), 2 * row, "{}", file.artifact);
                assert_eq!(two.sequences, Some(2));
                compared += 1;
            }
        }
        assert!(
            compared > 0,
            "a file was planned for one sequence and for two"
        );
    }

    /// A-F06-55 (D-F06-94): a plan at 65, 80 and 95 per cent of a device carries the three
    /// labels of a policy that states them, and none with a policy that does not.
    #[test]
    fn a55_a_plan_at_65_80_and_95_per_cent_carries_the_three_labels() {
        let policy: PolicyIndex = serde_json::from_value(serde_json::json!({
            "schema": "ever-fire/kb@1", "index": "policy",
            "intents": null, "residency": null, "licences": null, "hosts": null,
            "thresholds": {
                "fill_labels": [
                    { "id": "room", "below": 0.70 },
                    { "id": "snug", "below": 0.90 },
                    { "id": "tight" }
                ],
                "sources": [], "reviewed": "2026-11-20"
            }
        }))
        .unwrap();
        let labelled = ThresholdsPolicy::from_open(policy.thresholds.as_ref().unwrap()).unwrap();
        let unlabelled = thresholds();
        assert_eq!(unlabelled.fill_labels.len(), 0);
        // A device whose budget is 120 and whose margin is 20: a hundred to use.
        let plan_at = |held: u64| MemoryPlan {
            placement: PlacementKind::Full,
            context: Some(4096),
            context_native: Some(4096),
            layers: Some(1),
            layers_on_best_device: Some(1),
            sequences: Some(1),
            devices: vec![DeviceMemory {
                device: RAM_DEVICE.to_owned(),
                pool: fire_types::kb::MemoryPool::Ram,
                budget_bytes: 120,
                headroom_bytes: 20,
                weights_bytes: held,
                kv_bytes: 0,
                state_bytes: 0,
                buffers_bytes: None,
                working_set_bytes: None,
                planned_bytes: held,
                spare_bytes: 100 - held,
                fill: None,
                floor: None,
            }],
            total_bytes: held,
            buffers: Vec::new(),
            notes: Vec::new(),
            working_set: Vec::new(),
        };
        for (held, word) in [(65, "room"), (80, "snug"), (95, "tight")] {
            let mut plan = plan_at(held);
            label_fill(&mut plan, Some(&labelled));
            let fill = plan.devices[0].fill.clone().unwrap();
            #[allow(clippy::cast_precision_loss)]
            let share = held as f64 / 100.0;
            assert!((fill.share - share).abs() < 1e-12, "{}", fill.share);
            assert_eq!(fill.label.as_deref(), Some(word));

            let mut wordless = plan_at(held);
            label_fill(&mut wordless, Some(&unlabelled));
            assert_eq!(wordless.devices[0].fill.clone().unwrap().label, None);
            let mut none = plan_at(held);
            label_fill(&mut none, None);
            assert_eq!(none.devices[0].fill.clone().unwrap().label, None);
        }
        // What other slots hold counts: 40 planned beside 40 held by others is 80 per cent.
        let mut beside = plan_at(40);
        beside.devices[0].spare_bytes = 20;
        label_fill(&mut beside, Some(&labelled));
        assert_eq!(
            beside.devices[0].fill.clone().unwrap().label.as_deref(),
            Some("snug")
        );
        // A device with nothing usable is no share at all.
        let mut empty = plan_at(0);
        empty.devices[0].headroom_bytes = 120;
        empty.devices[0].spare_bytes = 0;
        label_fill(&mut empty, Some(&labelled));
        assert_eq!(empty.devices[0].fill, None);
    }
}
