// SPDX-License-Identifier: Apache-2.0
//! What the estimator is asked and what it answers (spec F06): a candidate, its memory plan, its
//! speed estimate, and the ranked list with the reason each candidate was kept or kept out.
//!
//! These are the types the agent loop (F09), the local API (F12) and the command line read. Three
//! rules hold for all of them:
//!
//! * **A number that is not known is absent.** An `Option` here is never a polite zero: `None`
//!   means the knowledge base or the probe did not say, and a coded [`Reason`] beside it says
//!   which of the two and what was missing.
//! * **Nothing is dropped in silence.** Every candidate the catalog offers for the slot is in
//!   [`Ranking::ranked`] or in [`Ranking::filtered`], and every one in `filtered` says why.
//! * **A speed is a range with its evidence level.** There is no field that carries a single
//!   speed without the two ends beside it.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::kb::bench::TestKind;
use crate::kb::engine::BufferBasis;
use crate::kb::model::{ArtifactTrust, KbModelFormat, QualityBasis, Restriction, SizeClass};
use crate::kb::priors::{Backend, MemoryPool, PriorBasis, PriorCoefficient, SpreadKind};
use crate::kb::vocab::Slot;
use crate::plan::{Estimate, EvidenceLevel, Placement};
use crate::service::MemoryClaim;
use crate::{Intent, KbRef};

/// The name of main memory as a device, in a memory plan and in `plan.json`'s placement map.
///
/// A graphics card is named by its stable device id; main memory has none, so it has this name.
pub const RAM_DEVICE: &str = "ram";

// ── the request ──────────────────────────────────────────────────────────────

/// What the ranking is asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RankRequest {
    /// The intent to rank for.
    pub intent: Intent,
    /// The slot to fill.
    pub slot: Slot,
    /// What the model is for, by the id of one of the release's workloads (spec F06, D-F06-44).
    /// Absent: the release's default workload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workload: Option<String>,
    /// The task quality is judged for, as the model entries name their tasks. Absent: quality is
    /// not judged, and the ranking says so on every candidate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The engines that can be used on this machine, as the caller's own filter found them.
    /// Absent: every engine a model file names is taken as usable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engines: Option<Vec<KbRef>>,
    /// The backend each engine would run on here, as the caller's choice of recipe variant
    /// found it. The prior table keys its rows on the backend they were measured on, so a
    /// candidate whose engine has no entry here matches only the rows that name no backend.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub backends: BTreeMap<KbRef, Backend>,
    /// Only this model: what "pick another model" asks. Its candidates are still judged by every
    /// filter, so the answer shows whether it fits and what it would do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<KbRef>,
    /// What the user allows.
    #[serde(default)]
    pub licence: LicenceConstraints,
    /// What the slots of the same plan decided before this one already hold, one claim per
    /// slot (spec F06, D-F06-69; F09, D-F09-96). Each device's budget less its headroom is
    /// reduced by what is reserved on it before a candidate is planned. Empty: nothing is
    /// reserved, and the ranking is what it was before there could be.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reserved: Vec<MemoryClaim>,
    /// Limit text cache growth when rechecking an approved choice (D-F09-161).
    /// Only the in-process checkpoint sets this from the review.
    #[serde(skip)]
    pub reviewed_context: Option<u64>,
    /// Which models nobody has run the ranking may judge (spec F09, D-F09-142). `none`, the
    /// default: not one, which is what every plan nobody asked otherwise is made from.
    #[serde(default, skip_serializing_if = "UntestedAsk::is_none")]
    pub untested: UntestedAsk,
}

/// Which models of the knowledge base's unverified tier a ranking may judge (spec F09,
/// D-F09-142; F06, D-F06-100). Whatever it says, every curated candidate stands before every one
/// of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UntestedAsk {
    /// None of them.
    #[default]
    None,
    /// The one a person named, by its model id.
    Named(KbRef),
    /// Every one a person took on this machine: they asked to see the untested models.
    All,
}

impl UntestedAsk {
    /// Whether it asks for none.
    pub const fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    /// Whether the model of this id may be judged.
    pub fn admits(&self, model: &str) -> bool {
        match self {
            Self::None => false,
            Self::Named(named) => named.as_str() == model,
            Self::All => true,
        }
    }
}

impl RankRequest {
    /// A request with nothing narrowed: every engine, every model, no task, no licence class
    /// switched on.
    pub fn new(intent: Intent, slot: Slot) -> Self {
        Self {
            intent,
            slot,
            workload: None,
            task: None,
            engines: None,
            backends: BTreeMap::new(),
            model: None,
            licence: LicenceConstraints::default(),
            reserved: Vec::new(),
            reviewed_context: None,
            untested: UntestedAsk::None,
        }
    }
}

/// The licence constraints the user set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LicenceConstraints {
    /// Restrictions the user has switched on. A model whose licence carries a restriction that
    /// the knowledge base's licences policy marks as off by default is offered only when the
    /// restriction is listed here.
    #[serde(default)]
    pub enabled: Vec<Restriction>,
}

// ── a candidate ──────────────────────────────────────────────────────────────

/// One thing that could fill a slot: a model file on an engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Candidate {
    /// The slot.
    pub slot: Slot,
    /// The engine that would load the file.
    pub engine: KbRef,
    /// The backend the engine would run on, when the request states one for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<Backend>,
    /// The model.
    pub model: KbRef,
    /// The model's family.
    pub family: KbRef,
    /// The model file.
    pub artifact: KbRef,
    /// The file's format.
    pub format: KbModelFormat,
    /// The quantisation's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quant: Option<String>,
    /// Bits per weight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpw: Option<f64>,
    /// The model's size class.
    pub size_class: SizeClass,
    /// Who made the file.
    pub trust: ArtifactTrust,
    /// The file's size, from its pin. Absent when the release has no pin for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weights_bytes: Option<u64>,
}

// ── the memory plan ──────────────────────────────────────────────────────────

/// Where a model's memory goes, and the context that results.
///
/// The context cache is planned at 16-bit precision. Context is an outcome of fit: `context` is
/// the largest the placement holds, never more than the model's native length.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MemoryPlan {
    /// How the model is placed.
    pub placement: PlacementKind,
    /// The context length that would be served, in tokens. Absent for a slot whose model is
    /// served without one (`stt`, `tts`, `image`, `video`; spec F06, D-F06-64, D-F06-67).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// The model's native context length. Absent where the entry states none, for a slot that
    /// is planned without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_native: Option<u64>,
    /// How many layers the model has. Absent where the entry states no architecture, for a slot
    /// that is planned without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<u32>,
    /// How many of them are on the best device. All of them for a full placement. Absent with
    /// `layers`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers_on_best_device: Option<u32>,
    /// How many sequences the plan is computed for: the cache and the per-sequence state are
    /// planned for this many, each with `context` tokens (spec F06, D-F06-26). Absent: the
    /// plan was written before a plan stated it. Absent is not stated, and is never one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequences: Option<u32>,
    /// The memory planned on each device that holds any, the best device first.
    pub devices: Vec<DeviceMemory>,
    /// Everything planned, summed over the devices.
    pub total_bytes: u64,
    /// What the engine's buffers rest on: one entry per term the engine's article states, with
    /// its bytes for this model. Empty when the article states none, and the notes then say so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buffers: Vec<BufferEvidence>,
    /// What a reader of the plan must know: a term the knowledge base gives no figure for, a
    /// context that memory cut short.
    #[serde(default)]
    pub notes: Vec<Reason>,
    /// What the model's working set rests on, for a slot whose model holds one beyond its
    /// weights and its engine's buffers (`stt`, `tts`, `image`, `video`; spec F06, D-F06-67):
    /// one entry per term of the entry's `serving.working_set`, with its bytes for this plan.
    /// Empty: the slot holds none, and the plan is written as it was before there could be.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub working_set: Vec<WorkingSetEvidence>,
}

/// One term of a model's working set as it was planned: how much, and where the figure came
/// from (spec F06, D-F06-67). Kept apart, as an engine's buffer terms are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkingSetEvidence {
    /// The model entry that states the term.
    pub model: KbRef,
    /// The term's id in the entry.
    pub term: String,
    /// The term for this plan, in bytes: its size, or its bytes per pixel times the plan's
    /// pixels (and frames).
    pub bytes: u64,
    /// What the term rests on.
    pub basis: BufferBasis,
    /// What the knowledge base says of the term.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One term of an engine's buffers as it was planned: how much, and where the number came from.
///
/// The planner adds the terms together on the best device. Each is kept apart here so that a
/// reader can see which part of the sum the engine's own documentation states and which part is
/// a proposal, the same way a speed carries the prior it rests on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BufferEvidence {
    /// The engine article that states the term.
    pub engine: KbRef,
    /// The term's id in that article.
    pub term: String,
    /// The term for this model, in bytes.
    pub bytes: u64,
    /// What the term rests on.
    pub basis: BufferBasis,
    /// What the knowledge base says of the term.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What a plan's memory rests on, and so what its engine must be started with (spec F06,
/// D-F06-26, D-F06-42). A recipe reads them as the facts [`ServeFacts::CONTEXT`],
/// [`ServeFacts::SEQUENCES`], [`ServeFacts::LAYERS_ON_DEVICE`] and [`ServeFacts::SPLIT`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServeFacts {
    /// The context **one sequence** is served with, in tokens. An engine whose own option is
    /// a total for all sequences is handed the product by its recipe; this figure never
    /// changes meaning with the engine. Absent: the slot has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// How many sequences are served at once. Absent: not stated, and never taken to be one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequences: Option<u32>,
    /// How many of the model's layers the plan places on the best device: all of them in a full
    /// placement, on a card or on the processor (D-F06-42). Layers as the model's entry counts
    /// them; which option of an engine they become is the knowledge base's. Absent: no memory
    /// plan stated it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers_on_device: Option<u32>,
    /// Whether the plan places the model's other layers in system memory: true exactly for a
    /// partial offload (D-F06-42). Absent: no memory plan stated it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<bool>,
}

impl ServeFacts {
    /// The name of the fact a recipe reads for [`ServeFacts::context`].
    pub const CONTEXT: &'static str = "plan.context";
    /// The name of the fact a recipe reads for [`ServeFacts::sequences`].
    pub const SEQUENCES: &'static str = "plan.sequences";
    /// The name of the fact a recipe reads for [`ServeFacts::layers_on_device`].
    pub const LAYERS_ON_DEVICE: &'static str = "plan.layers_on_device";
    /// The name of the fact a recipe reads for [`ServeFacts::split`].
    pub const SPLIT: &'static str = "plan.split";

    /// The facts as a recipe reads them: each one that is stated, by its name, with its value,
    /// in the order they are named above. One that is absent is not in the list: it is not
    /// there to read, and is never a nought or `false`.
    pub fn facts(&self) -> Vec<(&'static str, Value)> {
        let mut facts = Vec::new();
        if let Some(context) = self.context {
            facts.push((Self::CONTEXT, Value::from(context)));
        }
        if let Some(sequences) = self.sequences {
            facts.push((Self::SEQUENCES, Value::from(sequences)));
        }
        if let Some(layers) = self.layers_on_device {
            facts.push((Self::LAYERS_ON_DEVICE, Value::from(layers)));
        }
        if let Some(split) = self.split {
            facts.push((Self::SPLIT, Value::from(split)));
        }
        facts
    }

    /// The facts an engine started from this plan must be handed (spec F04, D-F04-15,
    /// D-F04-104): the context and the sequences that are stated, and the layers on the device
    /// only when the plan splits — a whole model on its device is what an engine does unless
    /// it is told otherwise.
    pub fn applied(&self) -> Vec<&'static str> {
        let mut applied = Vec::new();
        if self.context.is_some() {
            applied.push(Self::CONTEXT);
        }
        // The sequences share the context's cache: a plan with no context — a model of a slot
        // that holds a working set per request instead (spec F06, D-F06-82) — has no cache for
        // an engine to be told to share, and its one request at a time is the definition's.
        if self.sequences.is_some() && self.context.is_some() {
            applied.push(Self::SEQUENCES);
        }
        if self.split == Some(true) && self.layers_on_device.is_some() {
            applied.push(Self::LAYERS_ON_DEVICE);
        }
        applied
    }
}

impl MemoryPlan {
    /// What an engine started from this plan must be started with: the plan's own context
    /// and the number of sequences it was computed for (spec F06, D-F06-26).
    pub fn serve_facts(&self) -> ServeFacts {
        ServeFacts {
            context: self.context,
            sequences: self.sequences,
            layers_on_device: self.layers_on_best_device,
            split: Some(self.placement == PlacementKind::PartialOffload),
        }
    }

    /// What an instance started from this plan will hold, per device: the weights, the cache,
    /// the state and the buffers planned there (spec F06, D-F06-27). The budget and the
    /// headroom are not part of it: they are what the plan was checked against. `None`: the
    /// plan places nothing on any device, which is not a claim of nought.
    pub fn claim(&self) -> Option<crate::service::MemoryClaim> {
        let claimed: Vec<crate::service::ClaimedMemory> = self
            .devices
            .iter()
            .filter(|device| device.planned_bytes > 0)
            .map(|device| crate::service::ClaimedMemory {
                device: device.device.clone(),
                pool: device.pool,
                bytes: device.planned_bytes,
                floor: device.floor,
            })
            .collect();
        (!claimed.is_empty()).then_some(crate::service::MemoryClaim(claimed))
    }

    /// The plan in the shape `plan.json` keeps per slot: device → weights and cache.
    pub fn placement_map(&self) -> BTreeMap<String, Placement> {
        self.devices
            .iter()
            .map(|device| {
                (
                    device.device.clone(),
                    Placement {
                        weights_bytes: device.weights_bytes,
                        kv_bytes: Some(device.kv_bytes),
                    },
                )
            })
            .collect()
    }
}

/// How a model is placed across the machine's memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlacementKind {
    /// Everything on the best device.
    Full,
    /// Some layers on the best device and the rest in main memory.
    PartialOffload,
}

/// The memory planned on one device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DeviceMemory {
    /// The device: a card's stable id, or [`RAM_DEVICE`].
    pub device: String,
    /// The kind of memory it is.
    pub pool: MemoryPool,
    /// What the knowledge base's class rules allow a model to use here.
    pub budget_bytes: u64,
    /// The margin the knowledge base's thresholds keep free here.
    pub headroom_bytes: u64,
    /// Model weights.
    pub weights_bytes: u64,
    /// Context cache, at the plan's context.
    pub kv_bytes: u64,
    /// Fixed per-sequence state of the layers that keep one.
    pub state_bytes: u64,
    /// The engine's buffers planned on this device. Absent when the engine's article states
    /// none: the headroom is then the only allowance, and the plan's notes say so. Where the
    /// article states them they are planned on the best device, and the figure is nought on any
    /// other; [`MemoryPlan::buffers`] says what each part of it rests on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffers_bytes: Option<u64>,
    /// The model's working set planned on this device (spec F06, D-F06-67): on the best device,
    /// nought on any other. Absent: the slot holds none (`text`, `embeddings`, `rerank`), and
    /// the plan is written as it was before there could be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_set_bytes: Option<u64>,
    /// Weights, cache, state, buffers and working set together.
    pub planned_bytes: u64,
    /// What is left of the budget after the headroom and everything planned.
    pub spare_bytes: u64,
    /// How full the device is (spec F06, D-F06-94). Absent: the plan was made before a plan
    /// stated it, or the device has no usable memory to be a share of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<DeviceFill>,
    /// What has to stay available here whenever the plan's engine is started (spec F06,
    /// D-F06-113). Absent: the budget did not come from the memory the machine had available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<crate::service::MemoryFloor>,
}

impl DeviceMemory {
    /// What a model may use here: the budget less the margin the thresholds keep free.
    pub fn usable_bytes(&self) -> u64 {
        self.budget_bytes.saturating_sub(self.headroom_bytes)
    }

    /// What is held of it: everything this plan places here and what the slots planned before
    /// it hold here (spec F06, D-F06-69) — the usable memory less what is to spare.
    pub fn held_bytes(&self) -> u64 {
        self.usable_bytes().saturating_sub(self.spare_bytes)
    }
}

/// How full a device of a plan is (spec F06, D-F06-94): the share of its usable memory that is
/// held, and the word of the release's thresholds for that share.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DeviceFill {
    /// Held bytes over usable bytes, from nought to one.
    pub share: f64,
    /// The id of the first `fill_labels` entry the share is below (`room`, `snug`, `tight`
    /// today). The words a person reads for it are the page's and the terminal's; an id they
    /// have no word for is shown as the share alone. Absent: the release states no labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

// ── the speed estimate ───────────────────────────────────────────────────────

/// How fast a candidate is expected to generate, as a range with its evidence level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeedEstimate {
    /// How much the numbers can be trusted. `prior` until something has been measured on this
    /// machine.
    pub level: EvidenceLevel,
    /// Generation speed in tokens per second.
    pub tg_tps: SpeedRange,
    /// The context depth the figure is for, in tokens.
    pub depth: u64,
    /// What the figure rests on, per device that holds weights.
    pub basis: Vec<SpeedBasis>,
}

impl SpeedEstimate {
    /// The estimate in the shape `plan.json` keeps per slot: the level, `tg_tps` as
    /// `[low, high]`, and the middle beside it.
    pub fn to_estimate(&self) -> Estimate {
        let mut metrics = BTreeMap::new();
        metrics.insert(
            "tg_tps".to_owned(),
            Value::from(vec![self.tg_tps.low, self.tg_tps.high]),
        );
        metrics.insert("tg_tps_mid".to_owned(), Value::from(self.tg_tps.mid));
        Estimate {
            level: self.level,
            metrics,
        }
    }
}

/// The estimate of a slot other than `text`, in the slot's own figure and unit (spec F06,
/// D-F06-64, D-F06-66, D-F06-68): a range with its evidence level, as a speed is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SlotEstimate {
    /// How much the figure can be trusted.
    pub level: EvidenceLevel,
    /// The test kind whose figure this is: `emb_tps`, `asr_rtf`, `tts_rtf`, `img_s`, `vid_s`.
    /// [`TestKind::higher_is_better`] says which way is better.
    pub metric: TestKind,
    /// The figure, in the metric's unit.
    pub figure: SpeedRange,
    /// Beside `tts_rtf`: the milliseconds to the first audio of an answer. Absent: no prior
    /// states it, or the slot is not `tts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_audio_ms: Option<SpeedRange>,
    /// What the figure rests on, per device that holds weights.
    pub basis: Vec<SlotBasis>,
}

impl SlotEstimate {
    /// The estimate in the shape `plan.json` keeps per slot: the level, the figure as
    /// `[low, high]` under the metric's name, and the middle beside it (`<metric>_mid`); for
    /// speech, the first audio's milliseconds the same way.
    pub fn to_estimate(&self) -> Estimate {
        let mut metrics = BTreeMap::new();
        let mut put = |name: &str, range: SpeedRange| {
            metrics.insert(name.to_owned(), Value::from(vec![range.low, range.high]));
            metrics.insert(format!("{name}_mid"), Value::from(range.mid));
        };
        put(self.metric.as_str(), self.figure);
        if let Some(first) = self.first_audio_ms {
            put(TestKind::TtsTtfaMs.as_str(), first);
        }
        Estimate {
            level: self.level,
            metrics,
        }
    }
}

/// What a slot's figure rests on, for the weights held on one device: the prior row that
/// applied and each ratio it was scaled by (spec F06, D-F06-68).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SlotBasis {
    /// The device.
    pub device: String,
    /// The kind of memory it is.
    pub pool: MemoryPool,
    /// The coefficient the row states.
    pub coefficient: PriorCoefficient,
    /// The prior row that applied, by its id in the knowledge base's table.
    pub prior: String,
    /// How many measured rows that prior was pooled from. Nought for a proposal.
    pub prior_rows: u64,
    /// What the prior rests on.
    pub basis: PriorBasis,
    /// What the prior's range is. Absent when it states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spread: Option<SpreadKind>,
    /// Each ratio the coefficient's definition names, in the order applied. Empty: it names
    /// none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ratios: Vec<ScaleRatio>,
    /// The prior row whose mixture-of-experts factor was applied, for a model that is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moe_prior: Option<String>,
}

/// One ratio a slot's figure was scaled by: the plan's figure over the row's reference.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScaleRatio {
    /// What is compared.
    pub of: ScaleOf,
    /// The plan's figure: the model's active parameters in billions, or its pixels, steps or
    /// frames.
    pub plan: f64,
    /// The row's reference figure of the same.
    pub reference: f64,
}

/// What a [`ScaleRatio`] compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScaleOf {
    /// Active parameters, in billions.
    ActiveParams,
    /// Pixels of one image or frame.
    Pixels,
    /// Sampling steps.
    Steps,
    /// Frames of one clip.
    Frames,
}

/// A speed as a range. Always all three: there is no way to carry the middle without the ends.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeedRange {
    /// The low end.
    pub low: f64,
    /// The middle: the prediction, where one number is wanted for a comparison.
    pub mid: f64,
    /// The high end.
    pub high: f64,
}

/// What a speed estimate rests on, for the weights held on one device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeedBasis {
    /// The device.
    pub device: String,
    /// The kind of memory it is.
    pub pool: MemoryPool,
    /// The prior row that applied, by its id in the knowledge base's table.
    pub prior: String,
    /// How many measured rows that prior was pooled from. Nought for a proposal.
    pub prior_rows: u64,
    /// What the prior rests on: figures derived from published rows, or a proposal with no
    /// measurement behind it. A plan must be able to say which.
    pub basis: PriorBasis,
    /// What the prior's range is: percentiles, or the smallest and largest of a few rows.
    /// Absent when the prior states no range, and then the estimate's two ends rest on one
    /// figure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spread: Option<SpreadKind>,
    /// For a prior that is a fraction: the fact it is a fraction of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<String>,
    /// The value of that fact on this machine, in gigabytes per second.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bandwidth_gbps: Option<f64>,
    /// The bytes one token reads from this device.
    pub bytes_per_token: u64,
    /// The prior row whose mixture-of-experts factor was applied, for a model that is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moe_prior: Option<String>,
    /// The first `pp_reference_tps` row that applies to this device, found as the bandwidth row
    /// is: what a measured prompt speed is scaled by and named against when a benchmark states
    /// the row's coefficients (spec F18, D-F18-45). Absent: none applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pp_prior: Option<String>,
    /// That row's `reference_params_b`. Absent with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pp_reference_params_b: Option<f64>,
    /// What the rows this figure rests on rest on, named without an address (spec F06,
    /// D-F06-93): one entry for each kind of data each row names in its neutral references —
    /// the bandwidth row, the mixture-of-experts row and the fixed-cost row — with that row's
    /// count of rows. Empty: none of them names one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rests_on: Vec<PriorSource>,
    /// The fixed cost per token laid on this figure (spec F06, D-F06-92). Absent: no row of it
    /// applied, the row could not be used, or the model is not held whole on this device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overhead: Option<TokenOverhead>,
}

/// One kind of data a prior row rests on (spec F06, D-F06-93): never an address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PriorSource {
    /// The row, by its id in the knowledge base's table.
    pub prior: String,
    /// What the data is, as the row's neutral reference names it: `open-community-data`, which
    /// the plan reads as "derived from open community measurements". A word this build has no
    /// phrase for adds none.
    pub kind: String,
    /// How many rows the prior was pooled from.
    pub rows: u64,
}

impl PriorSource {
    /// The one kind a release names today.
    pub const OPEN_COMMUNITY_DATA: &'static str = crate::kb::NeutralSource::OPEN_COMMUNITY_DATA;
}

/// The fixed cost per token as it was laid on a figure (spec F06, D-F06-92): which row gave it
/// and what it was.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TokenOverhead {
    /// The `token_overhead_ms` row, by its id.
    pub prior: String,
    /// The fixed cost laid on the middle figure, in milliseconds: the row's value, or the cap
    /// where that is smaller.
    pub ms: f64,
    /// Whether the cap decided it: `max_share` of the reference file's own token time on this
    /// device was smaller than the row's value.
    pub capped: bool,
    /// The bytes one token reads at which the correction is nought, in gigabytes.
    pub reference_gb: f64,
}

// ── the ranking ──────────────────────────────────────────────────────────────

/// The answer: every candidate for the slot, ranked or kept out, with the reason.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Ranking {
    /// The intent it was ranked for.
    pub intent: Intent,
    /// The slot.
    pub slot: Slot,
    /// The workload it was ranked for: the one requested, or the release's default. Absent when
    /// the release defines none and none was named (spec F06, D-F06-44).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workload: Option<String>,
    /// The task quality was judged for. Absent when quality was judged for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The candidates that passed every filter, best first. The first is the deterministic
    /// default.
    #[serde(default)]
    pub ranked: Vec<RankedCandidate>,
    /// The candidates that were kept out, each with every reason that applied, in catalog order.
    #[serde(default)]
    pub filtered: Vec<FilteredCandidate>,
    /// What stood in the way of the ranking as a whole: a policy the release does not carry, an
    /// intent the policy does not define, a prior row that could not be read.
    #[serde(default)]
    pub problems: Vec<Reason>,
}

/// A candidate that passed every filter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RankedCandidate {
    /// Its position, from 1.
    pub rank: u32,
    /// The candidate.
    pub candidate: Candidate,
    /// Where its memory goes.
    pub memory: MemoryPlan,
    /// How fast it is expected to generate: the figure of `text`. Absent for a slot other than
    /// `text`, whose figure is `estimate` (spec F06, D-F06-64; F01, D-F01-46).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<SpeedEstimate>,
    /// What it scored.
    pub utility: Utility,
    /// Whether the model's entry suggests it for the requested intent.
    pub suggested_for_intent: bool,
    /// How far the nearest intent the entry suggests is from the requested one, on the intents
    /// policy's own `preference` axis: 0 when the entry suggests this intent. Absent when the
    /// entry suggests none, or the policy gives one of the two no position. The ranking orders by
    /// it first (spec F06, D-F06-24).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_distance: Option<f64>,
    /// Why it is where it is, in one sentence, for the user.
    pub why: String,
    /// What was read of its quality for the task, under an intent that ranks by it (spec F06,
    /// D-F06-45). Absent under any other intent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityReading>,
    /// What a reader must know about it: what was not judged, what needs the user's consent.
    #[serde(default)]
    pub notes: Vec<Reason>,
    /// For a slot other than `text`: its estimate in the slot's own figure (spec F06, §16).
    /// Absent for `text`, whose figure is `speed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<SlotEstimate>,
}

impl RankedCandidate {
    /// Its estimate in the shape `plan.json` keeps per slot: the generation speed of `text`, or
    /// the slot's own figure (spec F06, D-F06-64). `None`: neither was made, which a ranked
    /// candidate never is.
    pub fn to_estimate(&self) -> Option<Estimate> {
        match (&self.speed, &self.estimate) {
            (Some(speed), _) => Some(speed.to_estimate()),
            (None, Some(estimate)) => Some(estimate.to_estimate()),
            (None, None) => None,
        }
    }
}

/// A candidate's quality for the task, as it was read and adjusted (spec F06, D-F06-45):
/// `value = score × factor × retention`, each factor that is not known taken as one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QualityReading {
    /// The task.
    pub task: String,
    /// The metric the score is on. Absent when the policy names none for the task and the row
    /// states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<String>,
    /// The score as the knowledge base states it. Absent when the model has none for the task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    /// Who measured it. Absent when the row does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<QualityBasis>,
    /// The factor the policy takes a score of that basis at. Absent when it states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub factor: Option<f64>,
    /// The share of the score the candidate's build keeps. Absent when it is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<f64>,
    /// The value the ranking compared. Absent when there is no score.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
}

/// A candidate that was kept out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FilteredCandidate {
    /// The candidate.
    pub candidate: Candidate,
    /// Every reason it was kept out. Never empty.
    pub reasons: Vec<Reason>,
    /// Its memory plan, when the planner got that far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<MemoryPlan>,
    /// Its speed estimate, when the estimator got that far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<SpeedEstimate>,
    /// For a slot other than `text`: its estimate in the slot's own figure, when the estimator
    /// got that far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<SlotEstimate>,
}

/// What a candidate scored: a weighted geometric mean of the terms that every ranked candidate has.
///
/// A term that some candidates lack takes part in **no** candidate's score, so that a model is
/// never ranked up or down for having been measured: every score of one ranking is over the same
/// terms. The term's value is still shown on the candidates that have it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Utility {
    /// The score. Comparable between the candidates of one ranking only. Absent when no weighted
    /// term could be compared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    /// The quality term, when the model's quality for the task is known and the policy weighs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<UtilityTerm>,
    /// The speed term.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<UtilityTerm>,
    /// The fidelity term. Not computed in this milestone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fidelity: Option<UtilityTerm>,
    /// Whether every term the policy weighs took part in the score. False while a term is not
    /// computed, or was left out because some candidate lacks it; the ranking's problems say
    /// which.
    pub complete: bool,
}

/// One term of the utility.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UtilityTerm {
    /// The term's value.
    pub value: f64,
    /// Its weight, from the intents policy.
    pub weight: f64,
    /// Whether the term took part in the score. False for a term some other candidate of the
    /// ranking lacks.
    pub compared: bool,
}

/// A coded reason with its sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Reason {
    /// The reason, as a stable code.
    pub code: ReasonCode,
    /// The reason, in a sentence, with the figures that decided it.
    pub detail: String,
}

impl Reason {
    /// A reason.
    pub fn new(code: ReasonCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

/// Why a candidate was kept out, what a reader must know about one that was kept, or what stood
/// in the way of a ranking.
///
/// A code is added here and to the table of spec F06, §6 in the same pull request.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReasonCode {
    // ── a candidate is kept out ──────────────────────────────────────────────
    /// The estimator does not plan this slot yet.
    SlotNotPlanned,
    /// The model's status says it is no longer offered.
    StatusNotOffered,
    /// The model's `applies_to` does not hold on this machine, or reads a fact it does not
    /// report.
    NotApplicable,
    /// No engine that loads the file is usable on this machine.
    EngineNotUsable,
    /// The licence carries a restriction the user has not switched on.
    LicenceNotEnabled,
    /// The licences policy has no class for the licence's restriction, or states one this Fire
    /// cannot read, so what it requires is not known.
    LicenceClassUnknown,
    /// A known issue of the model applies to this machine.
    KnownIssue,
    /// The model names a known issue the release does not carry, so it cannot be judged.
    KnownIssueUnresolved,
    /// The quantisation is below the intent's floor for the model's size class.
    BelowQuantFloor,
    /// The intent sets a floor and the catalog does not say enough to compare the file with it.
    QuantFloorUnresolved,
    /// The release has no pin for the file, so its size is not known.
    SizeUnknown,
    /// The model entry lacks its context or its layers.
    PlanningFieldsMissing,
    /// The entry does not say enough to size the context cache.
    ContextCacheUnknown,
    /// The engine's article states buffers that cannot be sized for this model: a term needs the
    /// model's vocabulary and the entry states none, or a term is in a shape this Fire does not
    /// read.
    BuffersUnknown,
    /// The class rules gave no memory budget for this machine.
    MemoryBudgetUnknown,
    /// The knowledge base states no headroom for the kind of memory involved.
    HeadroomNotStated,
    /// The model's native context is shorter than the intent's working context.
    NativeContextBelowIntentMinimum,
    /// It does not fit at the intent's working context, in any placement.
    DoesNotFit,
    /// No prior row applies to a device that would hold weights.
    NoSpeedPrior,
    /// The prior that applies needs a bandwidth the probe did not report.
    BandwidthUnknown,
    /// The predicted speed is below the intent's floor.
    BelowSpeedFloor,
    /// The workload needs tool calling and the model's entry does not state it.
    ToolsRequired,
    /// The model's native context is shorter than the workload's working context.
    NativeContextBelowWorkloadMinimum,

    // ── a reader must know ───────────────────────────────────────────────────
    /// The model is marked experimental.
    Experimental,
    /// The engine's article states no buffers, so none is planned; the headroom is the only
    /// allowance.
    BuffersNotStated,
    /// Part of the buffers a plan sets aside is a proposal: no measurement stands behind it.
    BuffersAreAProposal,
    /// Memory holds less than the model's native context.
    ContextBelowNative,
    /// The model's quality for the task is not known. It is ranked on what is known, and never
    /// lower for the missing score.
    QualityUnknown,
    /// A prior the speed rests on states no range, so the two ends of the estimate are one
    /// number and say nothing about confidence.
    SpreadNotStated,
    /// A prior the speed rests on is a proposal: no measurement stands behind it.
    PriorIsAProposal,
    /// The speed was calibrated: measured on this machine, for this engine on these devices,
    /// and the prior's figure taken that many times (spec F06, D-F06-37).
    SpeedCalibrated,
    /// The low end of the predicted speed is below the intent's floor.
    SpeedFloorWithinRange,
    /// The licence needs a notice or the user's acceptance before the download.
    LicenceNeedsAcceptance,
    /// The hub hands the file only to an account that accepted the publisher's terms.
    Gated,
    /// Under an intent that ranks by quality for the task, the model has no score for it: it is
    /// ranked after every candidate that has one.
    QualityUnknownRankedLast,
    /// A candidate that keeps weights in system memory beside a card did not clear the intent's
    /// margin over the best one that runs whole on the device, or the intent never puts one
    /// first.
    OffloadDeferred,

    // ── the ranking as a whole ───────────────────────────────────────────────
    /// The release's catalog has no model for the slot.
    NoCandidates,
    /// The release carries no intents policy.
    IntentsPolicyMissing,
    /// The intents policy defines nothing for the requested intent.
    IntentNotInPolicy,
    /// The release carries no thresholds policy.
    ThresholdsPolicyMissing,
    /// The release carries no licences policy.
    LicencesPolicyMissing,
    /// A policy block, or a row of one, does not fit the schema this Fire reads. A row is left out
    /// and the rest of its policy is read.
    PolicyUnreadable,
    /// The release carries no class rules, so no memory budget can be derived.
    ClassRulesMissing,
    /// The intents policy carries no order of quantisation labels, so no floor can be judged.
    QuantLadderMissing,
    /// A prior row does not fit the shape this Fire reads, or its spread is unusable. It is
    /// left out.
    PriorUnreadable,
    /// The intents policy weighs a term the estimator does not compute yet.
    TermNotComputed,
    /// The intents policy weighs a term that some ranked candidates have no value for, so it took
    /// part in no candidate's score.
    TermNotCompared,
    /// The request names a workload the release does not define.
    WorkloadNotInPolicy,
    /// A model entry of the release does not fit the schema this Fire reads, so it is in no
    /// ranking; said in the ranking of its slot, or of every slot where its slot is no word this
    /// Fire reads (spec F03, D-F03-63).
    EntryUnreadable,
    /// A build of a model of the slot does not fit the schema this Fire reads, so it is not
    /// offered; the model's other builds are ranked (spec F03, D-F03-63).
    BuildUnreadable,

    // ── M6: every model type (spec F06, D-F06-67 … D-F06-70) ─────────────────
    /// Kept out: the model's entry states no `serving` block, which its slot needs.
    ServingNotStated,
    /// Kept out: a working-set term cannot be sized, or cannot be read.
    WorkingSetUnknown,
    /// A reader must know: part of the working set the plan sets aside has no measurement
    /// behind it.
    WorkingSetIsAProposal,
    /// A reader must know: the budget this candidate was planned against was reduced by what
    /// other slots of the plan hold.
    ReservedByOtherSlots,
    /// The ranking as a whole: the intents policy states no floor, cap or task for this slot.
    SlotPolicyNotStated,

    // ── a model nobody has run (spec F06, D-F06-98) ──────────────────────────
    /// A reader must know: nobody here has run this file. What is known is the file, its size
    /// and its digest from the hub at a commit; that the engine loads it, its chat template,
    /// tool calling and its quality are not.
    NotYetTested,
    /// A reader must know: the file states no layers, so the plan holds its weights and the
    /// engine's fixed buffers and not the cache of its context.
    ContextCacheNotCounted,
    /// A reader must know: the size class is that of the curated entry nearest in parameter
    /// count, because the file states none.
    SizeClassAssumed,

    // ── data that cannot mislead (spec F06, §18.1) ───────────────────────────
    /// A reader must know: the fixed cost per token of the row named was not laid on the
    /// estimate, because the row's `max_share` is not above nought and below one, or it states
    /// no reference size (D-F06-92).
    OverheadRowUnusable,
    /// A reader must know: the engine's build for this machine runs on the processor, so the
    /// model is planned in main memory with the processor's margin and prior, although the
    /// machine's best device is another (D-F06-95).
    RunsOnProcessor,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn memory() -> MemoryPlan {
        MemoryPlan {
            placement: PlacementKind::PartialOffload,
            context: Some(32_768),
            context_native: Some(131_072),
            layers: Some(32),
            layers_on_best_device: Some(20),
            sequences: Some(1),
            devices: vec![
                DeviceMemory {
                    device: "gpu:pci:0000:01:00.0".to_owned(),
                    pool: MemoryPool::Vram,
                    budget_bytes: 100,
                    headroom_bytes: 10,
                    weights_bytes: 50,
                    kv_bytes: 20,
                    state_bytes: 0,
                    buffers_bytes: None,
                    planned_bytes: 70,
                    spare_bytes: 20,
                    working_set_bytes: None,
                    fill: None,
                    floor: None,
                },
                DeviceMemory {
                    device: RAM_DEVICE.to_owned(),
                    pool: MemoryPool::Ram,
                    budget_bytes: 200,
                    headroom_bytes: 40,
                    weights_bytes: 30,
                    kv_bytes: 12,
                    state_bytes: 0,
                    buffers_bytes: None,
                    planned_bytes: 42,
                    spare_bytes: 118,
                    working_set_bytes: None,
                    fill: None,
                    floor: None,
                },
            ],
            total_bytes: 112,
            buffers: Vec::new(),
            notes: vec![Reason::new(
                ReasonCode::BuffersNotStated,
                "The knowledge base states no figure for compute buffers.",
            )],
            working_set: Vec::new(),
        }
    }

    #[test]
    fn a_memory_plan_gives_the_placement_map_of_the_plan_file() {
        let map = memory().placement_map();
        assert_eq!(map["gpu:pci:0000:01:00.0"].weights_bytes, 50);
        assert_eq!(map["gpu:pci:0000:01:00.0"].kv_bytes, Some(20));
        assert_eq!(map[RAM_DEVICE].weights_bytes, 30);
    }

    #[test]
    fn a_speed_estimate_is_a_range_with_its_level_in_the_plan_file_too() {
        let speed = SpeedEstimate {
            level: EvidenceLevel::Prior,
            tg_tps: SpeedRange {
                low: 3.0,
                mid: 4.5,
                high: 6.0,
            },
            depth: 0,
            basis: vec![SpeedBasis {
                device: RAM_DEVICE.to_owned(),
                pool: MemoryPool::Ram,
                prior: "prior.example".to_owned(),
                prior_rows: 0,
                basis: PriorBasis::Proposal,
                spread: None,
                of: Some("memory.measured_bandwidth_gbps".to_owned()),
                bandwidth_gbps: Some(12.5),
                bytes_per_token: 5_000_000_000,
                moe_prior: None,
                pp_prior: None,
                pp_reference_params_b: None,
                rests_on: Vec::new(),
                overhead: None,
            }],
        };
        let estimate = speed.to_estimate();
        assert_eq!(estimate.level, EvidenceLevel::Prior);
        assert_eq!(estimate.metrics["tg_tps"], json!([3.0, 6.0]));
        assert_eq!(estimate.metrics["tg_tps_mid"], json!(4.5));
        assert_eq!(
            serde_json::to_value(&estimate).unwrap(),
            json!({ "level": "prior", "tg_tps": [3.0, 6.0], "tg_tps_mid": 4.5 })
        );
    }

    #[test]
    fn a_ranking_round_trips_with_its_reasons() {
        let candidate = json!({
            "slot": "text", "engine": "engine.example", "backend": "cpu", "model": "model.example-9b",
            "family": "family.example", "artifact": "example-9b.gguf.q4-k-m", "format": "gguf",
            "quant": "Q4_K_M", "bpw": 4.85, "size_class": "small", "trust": "vendor",
            "weights_bytes": 80
        });
        let source = json!({
            "intent": "balanced",
            "slot": "text",
            "ranked": [],
            "filtered": [{
                "candidate": candidate,
                "reasons": [{ "code": "NO_SPEED_PRIOR", "detail": "No prior row applies to main memory." }],
                "memory": serde_json::to_value(memory()).unwrap()
            }],
            "problems": [{ "code": "PRIOR_UNREADABLE", "detail": "Row 2 has no `pool`." }]
        });
        let ranking: Ranking = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(ranking.intent, Intent::Balanced);
        assert_eq!(
            ranking.filtered[0].reasons[0].code,
            ReasonCode::NoSpeedPrior
        );
        assert_eq!(ranking.filtered[0].speed, None);
        assert_eq!(
            ranking.filtered[0].memory.as_ref().unwrap().placement,
            PlacementKind::PartialOffload
        );
        assert_eq!(serde_json::to_value(&ranking).unwrap(), source);
    }

    #[test]
    fn a_request_narrows_nothing_until_it_is_told_to() {
        let request = RankRequest::new(Intent::Smarter, Slot::Text);
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            json!({ "intent": "smarter", "slot": "text", "licence": { "enabled": [] } })
        );
        let narrowed: RankRequest = serde_json::from_value(json!({
            "intent": "smarter", "slot": "text", "task": "chat",
            "engines": ["engine.example"], "backends": { "engine.example": "vulkan" },
            "model": "model.example-9b",
            "licence": { "enabled": ["non-commercial"] }
        }))
        .unwrap();
        assert_eq!(narrowed.licence.enabled, [Restriction::NonCommercial]);
        assert_eq!(
            narrowed.backends[&KbRef::from("engine.example")],
            Backend::Vulkan
        );
        assert_eq!(narrowed.model.unwrap().as_str(), "model.example-9b");
    }

    #[test]
    fn a_reason_code_outside_the_list_is_refused() {
        assert!(serde_json::from_value::<ReasonCode>(json!("PROBABLY_FINE")).is_err());
        assert_eq!(
            serde_json::to_value(ReasonCode::NativeContextBelowIntentMinimum).unwrap(),
            json!("NATIVE_CONTEXT_BELOW_INTENT_MINIMUM")
        );
    }

    #[test]
    fn a_plan_states_what_its_engine_must_be_started_with() {
        let plan = memory();
        assert_eq!(
            plan.serve_facts(),
            ServeFacts {
                context: Some(32_768),
                sequences: Some(1),
                layers_on_device: Some(20),
                split: Some(true),
            }
        );
        assert_eq!(
            plan.serve_facts().facts(),
            [
                ("plan.context", json!(32_768)),
                ("plan.sequences", json!(1)),
                ("plan.layers_on_device", json!(20)),
                ("plan.split", json!(true))
            ]
        );
        assert_eq!(serde_json::to_value(&plan).unwrap()["sequences"], 1);

        // A plan written before a plan stated it reads back as not stated — never as one —
        // and the fact is then not there for a recipe to read.
        let mut written = serde_json::to_value(&plan).unwrap();
        written.as_object_mut().unwrap().remove("sequences");
        let old: MemoryPlan = serde_json::from_value(written.clone()).unwrap();
        assert_eq!(old.sequences, None);
        assert_eq!(
            old.serve_facts().facts()[0],
            ("plan.context", json!(32_768))
        );
        assert!(
            old.serve_facts()
                .facts()
                .iter()
                .all(|(name, _)| *name != "plan.sequences")
        );
        assert_eq!(serde_json::to_value(&old).unwrap(), written);
    }

    #[test]
    fn a_plan_states_where_its_layers_are_and_a_split_must_be_passed() {
        // A split (A-F06-25): the layers on the card, and the engine must be told them.
        let split = memory().serve_facts();
        assert_eq!(split.layers_on_device, Some(20));
        assert_eq!(split.split, Some(true));
        assert_eq!(
            split.applied(),
            ["plan.context", "plan.sequences", "plan.layers_on_device"]
        );

        // A full placement: every layer on the device, and nothing more to tell the engine.
        let mut full = memory();
        full.placement = PlacementKind::Full;
        full.layers_on_best_device = full.layers;
        let facts = full.serve_facts();
        assert_eq!(facts.layers_on_device, Some(32));
        assert_eq!(facts.split, Some(false));
        assert_eq!(facts.applied(), ["plan.context", "plan.sequences"]);

        // Nothing stated: nothing to read and nothing to apply, never a nought or `false`.
        assert_eq!(ServeFacts::default().facts(), Vec::new());
        assert_eq!(ServeFacts::default().applied(), Vec::<&str>::new());
        // What a document of an earlier build holds reads back without them.
        let earlier: ServeFacts =
            serde_json::from_value(json!({ "context": 8192, "sequences": 1 })).unwrap();
        assert_eq!((earlier.layers_on_device, earlier.split), (None, None));
    }

    #[test]
    fn an_older_plan_and_request_read_as_before() {
        // A request of today states nothing reserved and is written as it was.
        let request = RankRequest::new(Intent::Balanced, Slot::Text);
        let written = serde_json::to_value(&request).unwrap();
        assert!(!written.as_object().unwrap().contains_key("reserved"));
        assert_eq!(
            serde_json::from_value::<RankRequest>(written).unwrap(),
            request
        );
        // A memory plan of a text slot has no working set, on the plan or on a device.
        let plan = memory();
        let written = serde_json::to_value(&plan).unwrap();
        assert!(!written.as_object().unwrap().contains_key("working_set"));
        assert!(
            !written["devices"][0]
                .as_object()
                .unwrap()
                .contains_key("working_set_bytes")
        );
        assert_eq!(serde_json::from_value::<MemoryPlan>(written).unwrap(), plan);

        // A request told what other slots hold names each claim.
        let mut reserved = RankRequest::new(Intent::Balanced, Slot::Stt);
        reserved.reserved = vec![MemoryClaim(vec![crate::service::ClaimedMemory {
            device: RAM_DEVICE.to_owned(),
            pool: MemoryPool::Ram,
            bytes: 8 << 30,
            floor: None,
        }])];
        let written = serde_json::to_value(&reserved).unwrap();
        assert_eq!(
            written["reserved"],
            json!([[{ "device": "ram", "pool": "ram", "bytes": 8_589_934_592_u64 }]])
        );
        assert_eq!(
            serde_json::from_value::<RankRequest>(written).unwrap(),
            reserved
        );
    }

    #[test]
    fn a_slot_estimate_names_its_metric_its_row_and_every_ratio() {
        let estimate = SlotEstimate {
            level: EvidenceLevel::Prior,
            metric: TestKind::ImgS,
            figure: SpeedRange {
                low: 40.0,
                mid: 60.0,
                high: 90.0,
            },
            first_audio_ms: None,
            basis: vec![SlotBasis {
                device: RAM_DEVICE.to_owned(),
                pool: MemoryPool::Ram,
                coefficient: PriorCoefficient::ImgSReference,
                prior: "prior.img-s-cpu".to_owned(),
                prior_rows: 0,
                basis: PriorBasis::Proposal,
                spread: None,
                ratios: vec![
                    ScaleRatio {
                        of: ScaleOf::ActiveParams,
                        plan: 6.0,
                        reference: 2.0,
                    },
                    ScaleRatio {
                        of: ScaleOf::Pixels,
                        plan: 262_144.0,
                        reference: 1_048_576.0,
                    },
                    ScaleRatio {
                        of: ScaleOf::Steps,
                        plan: 8.0,
                        reference: 20.0,
                    },
                ],
                moe_prior: None,
            }],
        };
        let written = serde_json::to_value(&estimate).unwrap();
        assert_eq!(written["metric"], json!("img_s"));
        assert_eq!(written["basis"][0]["coefficient"], json!("img_s_reference"));
        assert_eq!(written["basis"][0]["ratios"][1]["of"], json!("pixels"));
        assert!(!written.as_object().unwrap().contains_key("first_audio_ms"));
        assert_eq!(
            serde_json::from_value::<SlotEstimate>(written).unwrap(),
            estimate
        );
    }

    #[test]
    fn the_codes_of_every_model_type_are_written_as_the_spec_names_them() {
        for (code, word) in [
            (ReasonCode::ServingNotStated, "SERVING_NOT_STATED"),
            (ReasonCode::WorkingSetUnknown, "WORKING_SET_UNKNOWN"),
            (
                ReasonCode::WorkingSetIsAProposal,
                "WORKING_SET_IS_A_PROPOSAL",
            ),
            (ReasonCode::ReservedByOtherSlots, "RESERVED_BY_OTHER_SLOTS"),
            (ReasonCode::SlotPolicyNotStated, "SLOT_POLICY_NOT_STATED"),
        ] {
            assert_eq!(serde_json::to_value(code).unwrap(), json!(word));
            assert_eq!(
                serde_json::from_value::<ReasonCode>(json!(word)).unwrap(),
                code
            );
        }
        for (of, word) in [
            (ScaleOf::ActiveParams, "active_params"),
            (ScaleOf::Pixels, "pixels"),
            (ScaleOf::Steps, "steps"),
            (ScaleOf::Frames, "frames"),
        ] {
            assert_eq!(serde_json::to_value(of).unwrap(), json!(word));
        }
        let evidence = WorkingSetEvidence {
            model: KbRef::from("model.example-img"),
            term: "latents".to_owned(),
            bytes: 1 << 30,
            basis: BufferBasis::Proposal,
            note: Some("Proposal: one step's latents at the default size.".to_owned()),
        };
        let written = serde_json::to_value(&evidence).unwrap();
        assert_eq!(written["basis"], json!("proposal"));
        assert_eq!(
            serde_json::from_value::<WorkingSetEvidence>(written).unwrap(),
            evidence
        );
    }

    /// The members of D-F06-92 … D-F06-95 (spec F06): written as the spec names them, and a
    /// plan or a basis of an earlier build reads back without them.
    #[test]
    fn a_device_says_how_full_it_is_and_a_basis_what_it_rests_on() {
        for (code, word) in [
            (ReasonCode::OverheadRowUnusable, "OVERHEAD_ROW_UNUSABLE"),
            (ReasonCode::RunsOnProcessor, "RUNS_ON_PROCESSOR"),
        ] {
            assert_eq!(serde_json::to_value(code).unwrap(), json!(word));
        }

        let mut plan = memory();
        let card = &mut plan.devices[0];
        assert_eq!(card.usable_bytes(), 90);
        assert_eq!(
            card.held_bytes(),
            70,
            "what this plan places, and nothing else here"
        );
        card.fill = Some(DeviceFill {
            share: 70.0 / 90.0,
            label: Some("snug".to_owned()),
        });
        let written = serde_json::to_value(&plan).unwrap();
        assert_eq!(written["devices"][0]["fill"]["label"], "snug");
        assert!(
            !written["devices"][1]
                .as_object()
                .unwrap()
                .contains_key("fill"),
            "a device with no fill states none"
        );
        assert_eq!(serde_json::from_value::<MemoryPlan>(written).unwrap(), plan);

        // What the slots planned before it hold is held too (D-F06-69).
        let ram = &plan.devices[1];
        assert_eq!(ram.usable_bytes(), 160);
        assert_eq!(ram.held_bytes(), 42);

        let basis = SpeedBasis {
            device: RAM_DEVICE.to_owned(),
            pool: MemoryPool::Ram,
            prior: "prior.card.rated.fraction".to_owned(),
            prior_rows: 12,
            basis: PriorBasis::Derived,
            spread: Some(SpreadKind::P10P90),
            of: Some("summary.best_device_rated_bandwidth_gbps".to_owned()),
            bandwidth_gbps: Some(448.0),
            bytes_per_token: 2_000_000_000,
            moe_prior: None,
            pp_prior: None,
            pp_reference_params_b: None,
            rests_on: vec![PriorSource {
                prior: "prior.card.rated.fraction".to_owned(),
                kind: PriorSource::OPEN_COMMUNITY_DATA.to_owned(),
                rows: 12,
            }],
            overhead: Some(TokenOverhead {
                prior: "prior.token-overhead".to_owned(),
                ms: 2.2,
                capped: false,
                reference_gb: 3.82,
            }),
        };
        let written = serde_json::to_value(&basis).unwrap();
        assert_eq!(written["rests_on"][0]["kind"], "open-community-data");
        assert_eq!(written["overhead"]["ms"], 2.2);
        assert_eq!(
            serde_json::from_value::<SpeedBasis>(written.clone()).unwrap(),
            basis
        );
        let mut earlier = written;
        let fields = earlier.as_object_mut().unwrap();
        fields.remove("rests_on");
        fields.remove("overhead");
        let earlier: SpeedBasis = serde_json::from_value(earlier).unwrap();
        assert!(earlier.rests_on.is_empty() && earlier.overhead.is_none());
    }
}
