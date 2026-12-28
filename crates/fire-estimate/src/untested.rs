// SPDX-License-Identifier: Apache-2.0
//! A model nobody has run, estimated from what it states (spec F06, §18.3: D-F06-98,
//! D-F06-100).
//!
//! A candidate of the knowledge base's unverified tier that is *like* a curated entry is planned
//! as that entry is, by the ordinary planner: its entry carries the curated one's layers. One
//! that is not states no layers, so the cache of its context and every buffer term that grows
//! with the model's shape cannot be sized. It is planned here, from what it does state: its
//! weights, to the byte, and the engine's buffers of a fixed size, whole on the best device, at
//! the working context. The plan says what it left out, and nothing in it is a number Fire made
//! up.

use fire_types::kb::{EngineEntry, ModelEntry};
use fire_types::{DeviceMemory, MemoryPlan, PlacementKind, Reason, ReasonCode};

use crate::budget::{Budgets, DeviceBudget};
use crate::buffers::EngineBuffers;
use crate::text::{gib, place};

/// Bytes in a gibibyte.
const BYTES_PER_GIB: f64 = 1_073_741_824.0;

/// The note every estimate of a model nobody has run carries (D-F06-98).
pub fn not_yet_tested(model: &ModelEntry) -> Reason {
    Reason::new(
        ReasonCode::NotYetTested,
        format!(
            "Nobody here has run `{}`. Known: the file, its size and its digest, from the hub at \
             a commit. Not known: that the engine loads it, its chat template, whether it calls \
             tools, and how good it is.",
            model.hub.repo
        ),
    )
}

/// The note of a size class taken from the curated entry nearest in parameter count.
pub fn size_class_assumed(model: &ModelEntry, from: &str) -> Reason {
    Reason::new(
        ReasonCode::SizeClassAssumed,
        format!(
            "`{}` states no size class; it is given `{}`'s, the curated text model nearest to its \
             {:.1} billion parameters, and the quantisation floors are read for that class.",
            model.hub.repo, from, model.params.total_b
        ),
    )
}

/// What every estimate of a model nobody has run says (D-F06-98): that nobody here has run it,
/// with what its size class was taken from when it states none; and, where it states no
/// parameter count, that neither its size class nor its speed can be read from it. Nothing for
/// any other model.
pub fn notes_of(model: &ModelEntry, notes: &mut Vec<Reason>, reasons: &mut Vec<Reason>) {
    if !fire_types::is_untested_model(&model.id) {
        return;
    }
    notes.push(not_yet_tested(model));
    if let Some(from) = fire_store::size_class_from(model) {
        notes.push(size_class_assumed(model, from));
    }
    if model.params.total_b <= 0.0 {
        reasons.push(Reason::new(
            ReasonCode::PlanningFieldsMissing,
            format!(
                "`{}` states no parameter count, so neither its size class nor its speed can be \
                 read from it.",
                model.hub.repo
            ),
        ));
    }
}

/// The engine's buffers of a fixed size, in bytes, and whether the article states any term
/// that needs the model's shape — which is then not counted.
fn fixed_buffers(engine: &EngineEntry) -> (u64, bool) {
    let mut bytes = 0_u64;
    let mut shaped = false;
    for term in &engine.buffers {
        match term.gib {
            Some(size)
                if term.bytes_per_vocab_entry.is_none()
                    && term.snapshots_per_sequence.is_none()
                    && term.tokens_per_sliding_cache.is_none() =>
            {
                // Whole bytes, rounded up: a planner never plans less than a term states. A
                // size that is no number of bytes is a term this plan cannot count.
                match crate::budget::whole_bytes(size * BYTES_PER_GIB) {
                    Some(whole) => bytes = bytes.saturating_add(whole),
                    None => shaped = true,
                }
            }
            _ => shaped = true,
        }
    }
    (bytes, shaped)
}

/// The memory of a model nobody has run that states no layers (D-F06-98): its weights and the
/// engine's fixed buffers, whole on the best device, at `floor` tokens — the working context —
/// and never above it.
///
/// # Errors
///
/// Every reason it cannot be planned, each with its code: no working context and no native one,
/// a native context shorter than the working one, no budget, an engine article that does not
/// read, or it does not fit.
pub fn plan_weights(
    model: &ModelEntry,
    weights: u64,
    buffers: &EngineBuffers<'_>,
    budgets: &Budgets,
    floor: Option<u64>,
    sequences: u32,
) -> Result<MemoryPlan, Vec<Reason>> {
    let native = model.context.map(|context| context.native);
    let Some(context) = floor.or(native) else {
        return Err(vec![Reason::new(
            ReasonCode::PlanningFieldsMissing,
            format!(
                "`{}` states no context, and this intent sets no working context, so the context \
                 it would be served at is not known.",
                model.hub.repo
            ),
        )]);
    };
    if let (Some(floor), Some(native)) = (floor, native)
        && native < floor
    {
        return Err(vec![Reason::new(
            ReasonCode::NativeContextBelowIntentMinimum,
            format!(
                "The native context of `{}` is {native} tokens, and this intent reserves a \
                 working context of {floor}.",
                model.hub.repo
            ),
        )]);
    }
    let (buffer_bytes, shaped) = match buffers {
        EngineBuffers::NotStated => (None, false),
        EngineBuffers::Stated(engine) => {
            let (bytes, shaped) = fixed_buffers(engine);
            (Some(bytes), shaped)
        }
        EngineBuffers::Unreadable(reason) => return Err(vec![reason.clone()]),
    };
    let best = budgets
        .best
        .as_ref()
        .map_err(|reason| vec![reason.clone()])?;
    let needed = weights.saturating_add(buffer_bytes.unwrap_or_default());
    if needed > best.available_bytes() {
        let short = needed - best.available_bytes();
        return Err(vec![Reason::new(
            ReasonCode::DoesNotFit,
            format!(
                "`{}` needs {} for its weights{} — the cache of its context not counted, because \
                 it states no layers — and {} allows {}: it is short by {} ({short} B). A model \
                 that states no layers is never split.",
                model.hub.repo,
                gib(needed),
                buffer_bytes
                    .map(|bytes| format!(" and the engine's fixed buffers ({})", gib(bytes)))
                    .unwrap_or_default(),
                place(&best.device),
                gib(best.available_bytes()),
                gib(short)
            ),
        )]);
    }
    let device = device(best, weights, buffer_bytes);
    let mut notes = vec![Reason::new(
        ReasonCode::ContextCacheNotCounted,
        format!(
            "`{}` states no layers, so this plan holds its weights{} and not the cache of its \
             context{}: the {} left on {} is all there is for it. Planned at {context} tokens{}.",
            model.hub.repo,
            if buffer_bytes.is_some() {
                " and the engine's buffers of a fixed size"
            } else {
                ""
            },
            if shaped {
                ", nor the buffer terms that grow with a model's shape"
            } else {
                ""
            },
            gib(device.spare_bytes),
            place(&best.device),
            if floor.is_some() {
                ", the working context"
            } else {
                ", its native context, because the intent sets no working context"
            }
        ),
    )];
    if buffer_bytes.is_none() {
        notes.push(Reason::new(
            ReasonCode::BuffersNotStated,
            "This release states no size for the engine's buffers, so none is planned.",
        ));
    }
    Ok(MemoryPlan {
        placement: PlacementKind::Full,
        context: Some(context),
        context_native: native,
        layers: None,
        layers_on_best_device: None,
        sequences: Some(sequences.max(1)),
        total_bytes: device.planned_bytes,
        devices: vec![device],
        buffers: Vec::new(),
        notes,
        working_set: Vec::new(),
    })
}

/// The memory planned on the best device: the weights and the buffers, nothing else.
fn device(budget: &DeviceBudget, weights: u64, buffers: Option<u64>) -> DeviceMemory {
    let planned = weights.saturating_add(buffers.unwrap_or_default());
    DeviceMemory {
        device: budget.device.clone(),
        pool: budget.pool,
        budget_bytes: budget.budget_bytes,
        headroom_bytes: budget.headroom_bytes,
        weights_bytes: weights,
        kv_bytes: 0,
        state_bytes: 0,
        buffers_bytes: buffers,
        working_set_bytes: None,
        planned_bytes: planned,
        spare_bytes: budget.available_bytes().saturating_sub(planned),
        // Labelled with the others, once the plan is whole (spec F06, D-F06-94).
        fill: None,
        floor: budget.floor,
    }
}
