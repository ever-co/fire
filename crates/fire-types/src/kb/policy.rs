// SPDX-License-Identifier: Apache-2.0
//! The policy files the planner and the ranking read, typed to the knowledge base's signed schema
//! (spec F06): `policy/intents.yaml`, `policy/thresholds.yaml`, `policy/licences.yaml` and
//! `policy/residency.yaml` (spec F09, D-F09-95), as `index/policy.json` carries them.
//!
//! `policy-intents.schema.json`, `policy-thresholds.schema.json` and `policy-licences.schema.json`
//! in `ever-co/fire-kb/schema/1/` are the contract. Almost everything in them is optional, and it
//! stays optional here: a number the knowledge base does not state is **absent**, and the planner
//! says so with a code instead of putting a number of its own in its place.
//!
//! [`crate::kb::PolicyIndex`] keeps each block as open JSON, so that a release whose policy a
//! slightly older Fire cannot read still loads. The `from_open` functions here are the doors.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Intent;
use crate::kb::article::SourceRef;
use crate::kb::model::{LicenceClass, QualityBasis, Restriction, SizeClass};
use crate::kb::predicate::Predicate;
use crate::kb::time::KbDate;
use crate::kb::vocab::{ConsentFlag, Slot};

/// A policy block as [`crate::kb::PolicyIndex`] carries it.
type Open = BTreeMap<String, Value>;

fn from_open<T: serde::de::DeserializeOwned>(block: &Open) -> Result<T, serde_json::Error> {
    serde_json::from_value(serde_json::to_value(block)?)
}

// ── policy/intents.yaml ──────────────────────────────────────────────────────

/// `policy/intents.yaml`: what each of the five intents means, as numbers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IntentsPolicy {
    /// One entry per intent the knowledge base defines. An intent with no entry cannot be ranked
    /// for, and the ranking says so.
    pub intents: Vec<IntentPolicy>,
    /// The quantisation labels in order, best first. `quant_floors` are read against it: a
    /// file is at or above a floor when its label stands at or before the floor's. Empty in a
    /// release that carries no ladder, and then no floor can be judged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quant_ladder: Vec<String>,
    /// What a model can be for, each with the task its quality is judged on and the floor every
    /// plan for it keeps (spec F06, D-F06-44, D-F06-47). Empty in a release from before them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workloads: Vec<WorkloadPolicy>,
    /// How a quality score is compared and adjusted (D-F06-45). Absent in a release from before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<QualityPolicy>,
    /// Where the numbers come from.
    pub sources: Vec<SourceRef>,
    /// When the file was last reviewed.
    pub reviewed: KbDate,
    /// What [`IntentsPolicy::from_open`] left out because this Fire does not read it (spec F03,
    /// D-F03-60): an intent, a workload, a key or a metric in a word of a newer knowledge base.
    /// Not part of the file: it is what the door found, never written and never read back.
    #[serde(skip)]
    #[schemars(skip)]
    pub unread: Vec<UnreadRow>,
    /// Fields a newer knowledge base of the same major added. Kept, never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Takes the keys of `map` that do not read as `Key` out of it, and says which. `owner` is put
/// before a key in what is said, so that a key of one intent is told from the same key of another.
fn leave_out_unread_keys<Key: serde::de::DeserializeOwned>(
    map: &mut Value,
    list: &'static str,
    owner: &str,
    unread: &mut Vec<UnreadRow>,
) {
    let Value::Object(entries) = map else {
        return;
    };
    entries.retain(
        |key, _| match serde_json::from_value::<Key>(Value::String(key.clone())) {
            Ok(_) => true,
            Err(error) => {
                unread.push(UnreadRow {
                    list,
                    subject: Some(format!("{owner}{key}")),
                    detail: error.to_string(),
                });
                false
            }
        },
    );
}

/// Takes the metrics whose kind does not read out of a `quality` block: the kind itself, and
/// every use of the metric. A metric with no kind is compared as "higher is better", so a kind
/// in a word this Fire does not know must never be dropped alone: the tasks judged on that
/// metric are then judged on none, which the ranking says, and never on one read the wrong way.
fn leave_out_unread_kinds(
    quality: &mut serde_json::Map<String, Value>,
    unread: &mut Vec<UnreadRow>,
) {
    let mut gone: Vec<String> = Vec::new();
    if let Some(Value::Object(kinds)) = quality.get_mut("metric_kinds") {
        kinds.retain(
            |metric, kind| match serde_json::from_value::<MetricKind>(kind.clone()) {
                Ok(_) => true,
                Err(error) => {
                    unread.push(UnreadRow {
                        list: "quality.metric_kinds",
                        subject: Some(metric.clone()),
                        detail: error.to_string(),
                    });
                    gone.push(metric.clone());
                    false
                }
            },
        );
    }
    let is_gone = |metric: &Value| {
        metric
            .as_str()
            .is_some_and(|named| gone.iter().any(|left_out| left_out == named))
    };
    if let Some(Value::Object(metrics)) = quality.get_mut("metrics") {
        metrics.retain(|_, metric| !is_gone(metric));
    }
    if let Some(Value::Array(retention)) = quality.get_mut("retention_metrics") {
        retention.retain(|metric| !is_gone(metric));
    }
}

impl IntentsPolicy {
    /// Reads the block out of `index/policy.json`.
    ///
    /// What is in a word of a newer knowledge base is left out, named in
    /// [`IntentsPolicy::unread`], and the rest is read as it stands (spec F03, D-F03-60):
    ///
    /// - an intent's row, or a workload's, that does not read: the row. A workload for a slot
    ///   this Fire has no word for is left out whole, never read as a workload for text;
    /// - a key of an intent's `quant_floors` or `slots`, or of `quality.basis_factors`, that is
    ///   no word of this Fire: that key. No model this Fire reads is of that size class, slot
    ///   or basis;
    /// - a metric whose kind is no word of this Fire: the kind and every use of the metric.
    ///
    /// # Errors
    ///
    /// The block itself does not fit: a list is not a list, or a member outside those named
    /// above does not read.
    pub fn from_open(block: &Open) -> Result<Self, serde_json::Error> {
        let mut block = block.clone();
        let mut unread = Vec::new();
        if let Some(Value::Array(rows)) = block.get_mut("intents") {
            for row in rows.iter_mut() {
                let owner = row
                    .get("id")
                    .and_then(Value::as_str)
                    .map(|id| format!("{id}: "))
                    .unwrap_or_default();
                if let Some(floors) = row.get_mut("quant_floors") {
                    leave_out_unread_keys::<SizeClass>(
                        floors,
                        "intents.quant_floors",
                        &owner,
                        &mut unread,
                    );
                }
                if let Some(slots) = row.get_mut("slots") {
                    leave_out_unread_keys::<Slot>(slots, "intents.slots", &owner, &mut unread);
                }
            }
        }
        leave_out_unread::<IntentPolicy>(&mut block, "intents", "id", &mut unread);
        leave_out_unread::<WorkloadPolicy>(&mut block, "workloads", "id", &mut unread);
        if let Some(Value::Object(quality)) = block.get_mut("quality") {
            if let Some(factors) = quality.get_mut("basis_factors") {
                leave_out_unread_keys::<QualityBasis>(
                    factors,
                    "quality.basis_factors",
                    "",
                    &mut unread,
                );
            }
            leave_out_unread_kinds(quality, &mut unread);
        }
        let mut policy: Self = from_open(&block)?;
        policy.unread = unread;
        Ok(policy)
    }

    /// What the knowledge base says about one intent.
    pub fn intent(&self, intent: Intent) -> Option<&IntentPolicy> {
        self.intents.iter().find(|found| found.id == intent)
    }

    /// The workload by its id.
    pub fn workload(&self, id: &str) -> Option<&WorkloadPolicy> {
        self.workloads.iter().find(|found| found.id == id)
    }

    /// The workload a request that names none is ranked for: the one marked `default`.
    pub fn default_workload(&self) -> Option<&WorkloadPolicy> {
        self.workloads.iter().find(|found| found.default)
    }
}

/// What a model is for, as the intents policy defines it (spec F06, D-F06-44, D-F06-47).
///
/// Every floor is optional: a workload that states none keeps the intent's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkloadPolicy {
    /// The workload's name, a slug (`chat`, `coding`, `agent`).
    pub id: String,
    /// The task its quality is judged on, as the model entries name their tasks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// Whether this is the workload a request that names none is ranked for. Exactly one is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
    /// The working context every plan for it reserves; the larger of this and the intent's applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_context: Option<u64>,
    /// How many sequences every plan for it serves at once, on one shared cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequences: Option<u32>,
    /// Whether a model must state that it calls tools.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requires_tools: bool,
    /// What a person reads to choose it, in a few plain words (the knowledge base's `KR-63`,
    /// its D-K05-9; spec F13, D-F13-38). Absent in a release from before it: a view then names
    /// the workload by its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// One plain sentence for a person on what it is for, with no figure: a view shows the
    /// figures of the fields above beside it (`KR-63`, D-K05-9). Absent in a release from before
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The slot it is a workload of (spec F09, D-F09-94; the knowledge base's D-K07-27).
    /// Absent: `text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<Slot>,
    /// Fields a newer knowledge base of the same major added. Kept, never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// How a quality score is compared and adjusted (spec F06, D-F06-45).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QualityPolicy {
    /// Per task, the one metric its scores are compared on. A task with none compares the first
    /// row of each model.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metrics: BTreeMap<String, String>,
    /// Per basis of a score, the factor it is taken at. A basis with none is taken at its score.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub basis_factors: BTreeMap<QualityBasis, f64>,
    /// The build-row metrics whose `value` is the share of the model's score its build keeps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retention_metrics: Vec<String>,
    /// Per metric of `metrics`, how its published figure becomes a score that is higher when
    /// better (spec F06, D-F06-70; the knowledge base's D-K07-26). Empty in a release from
    /// before it, whose metrics are all `higher`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metric_kinds: BTreeMap<String, MetricKind>,
    /// Fields a newer knowledge base of the same major added. Kept, never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// What one intent means.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IntentPolicy {
    /// The intent.
    pub id: Intent,
    /// The position on the one axis the user moves: 0 is speed above all, 1 is quality above all.
    pub preference: f64,
    /// How much each term of the utility weighs. A term with no weight takes no part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weights: Option<IntentWeights>,
    /// The predicted generation speed below which a candidate is not offered. `null` or absent:
    /// no floor.
    #[serde(default)]
    pub speed_floor_tps: Option<f64>,
    /// The working context the planner reserves before it considers shrinking anything else.
    /// `null` or absent: none is reserved.
    #[serde(default)]
    pub min_context: Option<u64>,
    /// The lowest quantisation allowed per size class, by the quantisation's name. A size class
    /// with no entry has no floor.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub quant_floors: BTreeMap<SizeClass, String>,
    /// Whether the intent ranks by quality for the workload's task (spec F06, D-F06-44,
    /// D-F06-46). Absent: it does not, and D-F06-24 orders it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quality_by_task: bool,
    /// The predicted generation speed at which the speed term is full: a faster candidate's term
    /// is this (D-F06-45a). Absent: the term is the predicted speed, uncapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_cap_tps: Option<f64>,
    /// The quality points a candidate that keeps weights in system memory beside a card must lead
    /// the best whole-on-device one by, to stand before it (D-F06-48).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offload_margin: Option<f64>,
    /// Whether a candidate that keeps weights in system memory beside a card never stands before
    /// the best whole-on-device one (D-F06-48).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub offload_never_first: bool,
    /// Floors, caps and a task for each slot other than `text`, each figure in the slot's own
    /// unit and direction (spec F06, D-F06-70; the knowledge base's D-K07-25). A slot with no
    /// entry has none, and its ranking says `SLOT_POLICY_NOT_STATED`. `text` keeps the intent's
    /// own members.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub slots: BTreeMap<Slot, SlotPolicy>,
    /// Fields a newer knowledge base of the same major added. Kept, never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// What an intent asks of a slot other than `text` (spec F06, D-F06-70).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SlotPolicy {
    /// The figure below which a candidate is not offered, in the slot's unit. For a figure where
    /// less is better, the largest figure accepted. Absent: no floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_floor: Option<f64>,
    /// The figure at which the speed term is full, in the slot's unit and direction. Absent: no
    /// cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_cap: Option<f64>,
    /// The task quality is judged on for the slot, as the model entries name their tasks.
    /// Absent: quality is judged for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// Fields a newer knowledge base of the same major added. Kept, never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// How a metric's published figure becomes a score that is higher when better (D-K07-26).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MetricKind {
    /// The published figure is the score.
    Higher,
    /// The published figure is an error rate in per cent, kept in the row's `value`; the score
    /// is 100 less it.
    #[serde(rename = "complement_of_100")]
    ComplementOf100,
}

// ── policy/residency.yaml ────────────────────────────────────────────────────

/// `policy/residency.yaml`: which slots stay loaded and which are loaded on demand, by rules
/// whose first that holds wins (spec F09, D-F09-95). `policy-residency.schema.json` is the
/// contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResidencyPolicy {
    /// The rules, in order. At least one.
    pub rules: Vec<ResidencyRule>,
    /// Where the rules come from.
    pub sources: Vec<SourceRef>,
    /// When the file was last reviewed.
    pub reviewed: KbDate,
    /// Fields a newer knowledge base of the same major added. Kept, never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl ResidencyPolicy {
    /// Reads the block out of `index/policy.json`.
    pub fn from_open(block: &Open) -> Result<Self, serde_json::Error> {
        from_open(block)
    }
}

/// One rule of the residency policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResidencyRule {
    /// The rule's id, a slug: what a plan records as `residency.rule`.
    pub id: String,
    /// When the rule holds: a predicate over the machine.
    pub when: Predicate,
    /// The slots that stay loaded.
    pub resident: Vec<Slot>,
    /// The slots loaded on demand.
    pub on_demand: Vec<Slot>,
    /// Seconds without a use after which an on-demand slot is unloaded. Absent: none is
    /// unloaded for being idle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_unload_s: Option<u64>,
}

/// How much each term of the utility weighs for one intent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IntentWeights {
    /// How good the model is at the task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<f64>,
    /// How fast it generates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    /// How little the quantisation costs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fidelity: Option<f64>,
}

// ── policy/thresholds.yaml ───────────────────────────────────────────────────

/// `policy/thresholds.yaml`: the numbers Fire's code does not contain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ThresholdsPolicy {
    /// A download at or above this size needs the user's consent to a large download.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub large_download_bytes: Option<u64>,
    /// The tuning loop's budget and stop rule (F06, from M3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuning: Option<TuningThresholds>,
    /// How far a re-estimate may move before the plan is shown again (F09).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub re_estimate_margin_percent: Option<f64>,
    /// Memory left unused on a device after the planner has placed everything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headroom: Option<Headroom>,
    /// How often each article type must be reviewed. The knowledge base's own business.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub review_interval_days: BTreeMap<String, u32>,
    /// How full a plan is, as a word (spec F06, D-F06-94; the knowledge base's D-K14-22): an
    /// ordered list over the share of a device's usable memory a plan fills, the last entry
    /// without `below`. Empty in a release that states none, and a plan then carries a share and
    /// no label.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fill_labels: Vec<FillLabel>,
    /// Where the numbers come from.
    pub sources: Vec<SourceRef>,
    /// When the file was last reviewed.
    pub reviewed: KbDate,
    /// Fields a newer knowledge base of the same major added. Kept, never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl ThresholdsPolicy {
    /// Reads the block out of `index/policy.json`.
    pub fn from_open(block: &Open) -> Result<Self, serde_json::Error> {
        from_open(block)
    }

    /// The label of a share of a device's usable memory: the id of the first entry of
    /// `fill_labels` whose `below` the share is under, or of the last entry, which states none
    /// and takes the rest (D-F06-94). `None` when the release states no labels, the share is not
    /// a figure, or the list ends with an entry that states a `below` the share is not under —
    /// a list the knowledge base's own check refuses, which gives no word rather than a wrong one.
    pub fn fill_label(&self, share: f64) -> Option<&str> {
        if !share.is_finite() {
            return None;
        }
        self.fill_labels
            .iter()
            .find(|label| label.below.is_none_or(|below| share < below))
            .map(|label| label.id.as_str())
    }
}

/// One entry of `fill_labels`: a word, and the share it is the word for up to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FillLabel {
    /// The word, as the knowledge base names it: `room`, `snug`, `tight` today. What a person
    /// reads for it is the page's and the terminal's.
    pub id: String,
    /// The share of usable memory the word is for, up to and not including. Absent on the last
    /// entry, which takes the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub below: Option<f64>,
    /// Members a newer knowledge base of the same major added. Kept, never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Memory left unused on a device, in gibibytes: one margin for each place a model, or a part of
/// one, can sit, named for the place.
///
/// Which key belongs to which place is structure, and it is here and in the knowledge base's
/// schema. How much each keeps is a number, and it is in the release. The knowledge base's rule
/// for the numbers is one sentence: where a class rule has already kept a margin out of the
/// budget, the key is nought, and where none has, the margin is kept in the key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Headroom {
    /// On a device with memory of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vram_gib: Option<f64>,
    /// In memory a card shares with the system: the pool the prior table calls `unified`.
    ///
    /// The class rules for that memory have already kept the system's share before the tier was
    /// read, so this is what is kept on top of it. A release from before the key existed states
    /// none, and a planner then keeps [`Headroom::ram_gib`] there: **absent is not nought**.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unified_gib: Option<f64>,
    /// In system memory, when the processor is the device the model runs on.
    ///
    /// The class rule for that path has already kept the desktop's share out of available memory
    /// before the tier was read, so this is what is kept *on top of* it — not the same share a
    /// second time. A release from before the key existed states none, and a planner then keeps
    /// [`Headroom::ram_gib`] here, which is what such a release means: **absent is not nought**.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processor_gib: Option<f64>,
    /// In system memory beside a card, for the part of a model kept off it. No class rule has
    /// kept anything there, so this is the desktop's share.
    ///
    /// It is also what a planner keeps in a place whose own key a release does not state: in
    /// shared memory without [`Headroom::unified_gib`], and on the processor's path without
    /// [`Headroom::processor_gib`]. With all four stated it has the one meaning above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ram_gib: Option<f64>,
}

/// The tuning loop's budget and stop rule.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TuningThresholds {
    /// How long one model may be tuned on one machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_seconds: Option<u64>,
    /// The gain below which tuning stops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_gain_below_percent: Option<f64>,
}

// ── policy/licences.yaml ─────────────────────────────────────────────────────

/// `policy/licences.yaml`: what each licence class requires before Fire downloads or runs the
/// thing it covers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LicencesPolicy {
    /// The classes this Fire reads. A row it does not read is in [`LicencesPolicy::unread`] and
    /// not here.
    pub classes: Vec<LicenceClassPolicy>,
    /// SPDX identifiers that always carry a restriction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub restricted_spdx: Vec<RestrictedSpdx>,
    /// Where the rules come from.
    pub sources: Vec<SourceRef>,
    /// When the file was last reviewed.
    pub reviewed: KbDate,
    /// The rows of `classes` and of `restricted_spdx` that [`LicencesPolicy::from_open`] left
    /// out because this Fire does not read them (spec F03, D-F03-53): a class, a step or a
    /// consent in a word of a newer knowledge base. Not part of the file: it is what the door
    /// found, never written and never read back.
    #[serde(skip)]
    #[schemars(skip)]
    pub unread: Vec<UnreadRow>,
    /// Fields a newer knowledge base of the same major added. Kept, never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// One row of a policy list that this Fire does not read (spec F03, D-F03-53). The row is left
/// out and the rest of its policy is read: one word of a newer knowledge base costs the row that
/// carries it and nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadRow {
    /// The list the row is of, as the file names it.
    pub list: &'static str,
    /// What the row calls itself, when it says so in a word: a class's `id`, an identifier's
    /// `spdx`.
    pub subject: Option<String>,
    /// Why the row does not read, as the reader said it.
    pub detail: String,
}

/// Takes the rows of `list` that do not read as `Row` out of `block`, and says which.
fn leave_out_unread<Row: serde::de::DeserializeOwned>(
    block: &mut Open,
    list: &'static str,
    named_by: &str,
    unread: &mut Vec<UnreadRow>,
) {
    // A list that is not a list is the block's problem, not a row's: the strict read says so.
    let Some(Value::Array(rows)) = block.get_mut(list) else {
        return;
    };
    rows.retain(|row| match serde_json::from_value::<Row>(row.clone()) {
        Ok(_) => true,
        Err(error) => {
            unread.push(UnreadRow {
                list,
                subject: row.get(named_by).and_then(Value::as_str).map(str::to_owned),
                detail: error.to_string(),
            });
            false
        }
    });
}

impl LicencesPolicy {
    /// Reads the block out of `index/policy.json`.
    ///
    /// The rows of `classes` and of `restricted_spdx` are read one by one (spec F03, D-F03-53):
    /// a row that does not fit — a class, a step or a consent in a word this Fire does not
    /// know — is left out and named in [`LicencesPolicy::unread`], and every other row is read
    /// as it stands. A model under a class that was left out finds no class, which keeps that
    /// model out and no other.
    ///
    /// # Errors
    ///
    /// The block itself does not fit: a list is not a list, or a member outside the two lists
    /// does not read.
    pub fn from_open(block: &Open) -> Result<Self, serde_json::Error> {
        let mut block = block.clone();
        let mut unread = Vec::new();
        leave_out_unread::<LicenceClassPolicy>(&mut block, "classes", "id", &mut unread);
        leave_out_unread::<RestrictedSpdx>(&mut block, "restricted_spdx", "spdx", &mut unread);
        let mut policy: Self = from_open(&block)?;
        policy.unread = unread;
        Ok(policy)
    }

    /// The row of `classes` for this word that was left out as unread, when there is one: the
    /// release says something of the class, and this Fire cannot read what.
    pub fn unread_class(&self, word: &str) -> Option<&UnreadRow> {
        self.unread
            .iter()
            .find(|row| row.list == "classes" && row.subject.as_deref() == Some(word))
    }

    /// The class that says what a restriction requires of the user.
    ///
    /// A restriction and the class that governs it carry the same word (`non-commercial`,
    /// `revenue-capped`, `territorial`), so the lookup is by that word and nothing here decides
    /// which class a restriction "really" belongs to. A restriction this Fire has no word for
    /// has no class, whatever the policy holds.
    pub fn class_of(&self, restriction: Restriction) -> Option<&LicenceClassPolicy> {
        if restriction == Restriction::Unknown {
            return None;
        }
        self.classes
            .iter()
            .find(|class| class.id.as_str() == restriction.as_str())
    }
}

/// What one licence class requires.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LicenceClassPolicy {
    /// The class.
    pub id: LicenceClass,
    /// The strongest step the class needs before a download.
    pub ui: LicenceUi,
    /// What the user has to agree to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub consent: Vec<ConsentFlag>,
    /// The class in a sentence, for the user.
    pub describe: String,
}

/// The strongest step a licence class needs before Fire downloads what it covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LicenceUi {
    /// Nothing.
    None,
    /// The user is told.
    Notice,
    /// The user accepts explicitly.
    Accept,
    /// Offered only when the user has switched the class on.
    OffByDefault,
}

/// An SPDX identifier that always carries a restriction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RestrictedSpdx {
    /// The identifier.
    pub spdx: String,
    /// The restriction it carries.
    pub restricted: Restriction,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kb::PolicyIndex;

    /// `index/policy.json` of knowledge-base release `edge` 43, byte for byte as the knowledge
    /// base's own compiler wrote it. Not written by hand: see the note beside the file.
    const COMPILED: &str = include_str!("../../tests/kb/edge-43/index/policy.json");

    fn compiled() -> PolicyIndex {
        serde_json::from_str(COMPILED).unwrap()
    }

    #[test]
    fn the_published_intents_read_as_the_knowledge_base_wrote_them() {
        let index = compiled();
        let intents = IntentsPolicy::from_open(index.intents.as_ref().unwrap()).unwrap();
        assert_eq!(intents.intents.len(), 5);

        let balanced = intents.intent(Intent::Balanced).unwrap();
        assert_eq!(balanced.preference, 0.5);
        assert_eq!(balanced.min_context, Some(32_768));
        assert_eq!(balanced.speed_floor_tps, None, "`null` is no floor");
        let weights = balanced.weights.unwrap();
        assert_eq!(
            (weights.quality, weights.speed, weights.fidelity),
            (Some(0.45), Some(0.45), Some(0.1))
        );
        assert_eq!(balanced.quant_floors[&SizeClass::XlMoe], "Q4_K_M");

        let smartest = intents.intent(Intent::Smartest).unwrap();
        assert_eq!(smartest.speed_floor_tps, Some(5.0));
        assert_eq!(smartest.quant_floors[&SizeClass::Large], "Q2_K");
        assert_eq!(smartest.quant_floors.len(), 6);

        // The ladder the floors are read against: every floor of every intent is a rung.
        assert_eq!(intents.quant_ladder.len(), 16);
        for intent in &intents.intents {
            for floor in intent.quant_floors.values() {
                assert!(intents.quant_ladder.contains(floor), "{floor}");
            }
        }
    }

    #[test]
    fn the_published_thresholds_read_as_the_knowledge_base_wrote_them() {
        let index = compiled();
        let thresholds = ThresholdsPolicy::from_open(index.thresholds.as_ref().unwrap()).unwrap();
        assert_eq!(thresholds.large_download_bytes, Some(2_147_483_648));
        let headroom = thresholds.headroom.unwrap();
        assert_eq!(headroom.vram_gib, Some(1.0));
        assert_eq!(headroom.ram_gib, Some(4.0));
        let tuning = thresholds.tuning.unwrap();
        assert_eq!(tuning.budget_seconds, Some(300));
        assert_eq!(tuning.stop_gain_below_percent, Some(3.0));
        assert_eq!(thresholds.re_estimate_margin_percent, Some(15.0));
        // The last release from before the processor's margin had a key of its own.
        assert_eq!(headroom.processor_gib, None);
    }

    #[test]
    fn the_processors_margin_reads_when_a_release_states_it_and_nought_is_a_stated_number() {
        // `index/policy.json` of release `edge` 45, the first that states the key. Copied out of
        // a compiled bundle like its neighbour: see the note beside the file.
        let index: PolicyIndex =
            serde_json::from_str(include_str!("../../tests/kb/edge-45/index/policy.json")).unwrap();
        let thresholds = ThresholdsPolicy::from_open(index.thresholds.as_ref().unwrap()).unwrap();
        let headroom = thresholds.headroom.unwrap();
        // Stated, and nought: `Some(0.0)` and `None` are two different things, and the planner
        // depends on the difference.
        assert_eq!(headroom.processor_gib, Some(0.0));
        assert_ne!(headroom.processor_gib, None);
        // The two margins that were already there are the ones the release before it stated.
        let before = ThresholdsPolicy::from_open(compiled().thresholds.as_ref().unwrap())
            .unwrap()
            .headroom
            .unwrap();
        assert_eq!(headroom.vram_gib, before.vram_gib);
        assert_eq!(headroom.ram_gib, before.ram_gib);
        // Nothing of the block falls into the fields this type does not know.
        assert!(!thresholds.extra.contains_key("headroom"));

        // Written back, the key is still there and still nought.
        let again = serde_json::to_value(&thresholds).unwrap();
        assert_eq!(again["headroom"]["processor_gib"], serde_json::json!(0.0));
        // And a policy without it writes none, so a release from before the key round-trips
        // without gaining one.
        let before = ThresholdsPolicy::from_open(compiled().thresholds.as_ref().unwrap()).unwrap();
        let written = serde_json::to_value(&before).unwrap();
        assert_eq!(written["headroom"].get("processor_gib"), None);
    }

    #[test]
    fn a_release_that_states_a_margin_for_every_place_reads_all_four() {
        // `index/policy.json` of release `edge` 53, which states a margin for memory a
        // card shares with the system. Copied out of a compiled bundle: see the note beside it.
        let index: PolicyIndex =
            serde_json::from_str(include_str!("../../tests/kb/edge-53/index/policy.json")).unwrap();
        let thresholds = ThresholdsPolicy::from_open(index.thresholds.as_ref().unwrap()).unwrap();
        let headroom = thresholds.headroom.unwrap();
        // Stated, and nought: not the same thing as absent.
        assert_eq!(headroom.unified_gib, Some(0.0));

        // The release before it states the other three, with the same numbers, and not this one.
        let before: PolicyIndex =
            serde_json::from_str(include_str!("../../tests/kb/edge-45/index/policy.json")).unwrap();
        let before = ThresholdsPolicy::from_open(before.thresholds.as_ref().unwrap())
            .unwrap()
            .headroom
            .unwrap();
        assert_eq!(before.unified_gib, None);
        assert_eq!(
            (headroom.vram_gib, headroom.processor_gib, headroom.ram_gib),
            (before.vram_gib, before.processor_gib, before.ram_gib)
        );
        // Every place has its key, so no margin of this release is read through a fallback.
        assert!(
            headroom.vram_gib.is_some()
                && headroom.unified_gib.is_some()
                && headroom.processor_gib.is_some()
                && headroom.ram_gib.is_some()
        );
        assert!(!thresholds.extra.contains_key("headroom"));

        // Written back, the key is still there; a release without it writes none.
        let again = serde_json::to_value(&thresholds).unwrap();
        assert_eq!(again["headroom"]["unified_gib"], serde_json::json!(0.0));
        let mut older = thresholds;
        older.headroom = Some(before);
        let written = serde_json::to_value(&older).unwrap();
        assert_eq!(written["headroom"].get("unified_gib"), None);
    }

    #[test]
    fn the_published_licence_classes_read_and_a_restriction_finds_its_class() {
        let index = compiled();
        let licences = LicencesPolicy::from_open(index.licences.as_ref().unwrap()).unwrap();
        assert_eq!(licences.classes.len(), 5);
        let class = licences.class_of(Restriction::NonCommercial).unwrap();
        assert_eq!(class.ui, LicenceUi::OffByDefault);
        assert_eq!(
            class.consent,
            [ConsentFlag::Licence, ConsentFlag::RestrictedLicence]
        );
        assert_eq!(
            licences.class_of(Restriction::RevenueCapped).unwrap().ui,
            LicenceUi::Accept
        );
        assert!(
            licences.class_of(Restriction::None).is_none(),
            "nothing restricts, so no class has anything to require"
        );
        assert_eq!(
            licences.restricted_spdx[0].restricted,
            Restriction::NonCommercial
        );
    }

    /// The licences policy as the knowledge base writes it since its classes were named for
    /// what they restrict (its K13, D-K13-23): nine classes.
    fn nine_classes() -> serde_json::Value {
        let class = |id: &str, ui: &str, consent: &[&str]| {
            let mut row = serde_json::json!({ "id": id, "ui": ui, "describe": "What it asks." });
            if !consent.is_empty() {
                row["consent"] = serde_json::json!(consent);
            }
            row
        };
        let both = ["licence", "restricted_licence"];
        serde_json::json!({
            "classes": [
                class("permissive", "none", &[]),
                class("copyleft", "notice", &[]),
                class("use-policy", "accept", &both),
                class("business-restricted", "accept", &both),
                class("revenue-capped", "accept", &both),
                class("non-commercial", "off-by-default", &both),
                class("research-only", "off-by-default", &both),
                class("territorial", "accept", &both),
                class("mixed", "accept", &["licence"]),
            ],
            "restricted_spdx": [{ "spdx": "CC-BY-NC-4.0", "restricted": "non-commercial" }],
            "sources": [{ "url": "https://example.org/x", "read": "2026-11-20" }],
            "reviewed": "2026-11-20"
        })
    }

    #[test]
    fn the_nine_classes_read_and_each_restriction_finds_the_class_of_its_word() {
        let block: Open = serde_json::from_value(nine_classes()).unwrap();
        let licences = LicencesPolicy::from_open(&block).unwrap();
        assert_eq!(licences.classes.len(), 9);
        assert_eq!(licences.unread, []);
        for (restriction, ui) in [
            (Restriction::Copyleft, LicenceUi::Notice),
            (Restriction::UsePolicy, LicenceUi::Accept),
            (Restriction::BusinessRestricted, LicenceUi::Accept),
            (Restriction::RevenueCapped, LicenceUi::Accept),
            (Restriction::Territorial, LicenceUi::Accept),
            (Restriction::NonCommercial, LicenceUi::OffByDefault),
            (Restriction::ResearchOnly, LicenceUi::OffByDefault),
        ] {
            let class = licences.class_of(restriction).unwrap();
            assert_eq!(class.ui, ui, "{restriction}");
            assert_eq!(class.id.as_str(), restriction.as_str());
        }
        assert!(licences.class_of(Restriction::None).is_none());
        assert!(licences.class_of(Restriction::Unknown).is_none());
        // Written back, it is the file: nothing was left out, so nothing is missing.
        assert_eq!(serde_json::to_value(&licences).unwrap(), nine_classes());
    }

    #[test]
    fn a_word_from_the_future_costs_its_row_and_not_the_policy() {
        // A newer knowledge base: a class this Fire has no word for, a class it knows whose
        // step it has no word for, a class it knows that asks a consent it has no word for, and
        // an identifier whose restriction it has no word for.
        let mut source = nine_classes();
        let rows = source["classes"].as_array_mut().unwrap();
        rows.push(serde_json::json!({
            "id": "field-of-use", "ui": "accept", "consent": ["licence"], "describe": "New."
        }));
        rows[4]["ui"] = serde_json::json!("accept-twice");
        rows[7]["consent"] = serde_json::json!(["licence", "place_confirmed"]);
        source["restricted_spdx"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({ "spdx": "Example-1.0", "restricted": "field-of-use" }));
        let block: Open = serde_json::from_value(source).unwrap();

        let licences = LicencesPolicy::from_open(&block).unwrap();
        // Seven of the ten rows read, in the file's order, exactly as they do without the
        // others.
        let whole =
            LicencesPolicy::from_open(&serde_json::from_value(nine_classes()).unwrap()).unwrap();
        let kept: Vec<&LicenceClassPolicy> = whole
            .classes
            .iter()
            .filter(|class| {
                !matches!(
                    class.id,
                    LicenceClass::RevenueCapped | LicenceClass::Territorial
                )
            })
            .collect();
        assert_eq!(licences.classes.iter().collect::<Vec<_>>(), kept);
        assert_eq!(licences.restricted_spdx, whole.restricted_spdx);

        // The four rows that do not read are named, each with why.
        let named: Vec<(&str, Option<&str>)> = licences
            .unread
            .iter()
            .map(|row| (row.list, row.subject.as_deref()))
            .collect();
        assert_eq!(
            named,
            [
                ("classes", Some("revenue-capped")),
                ("classes", Some("territorial")),
                ("classes", Some("field-of-use")),
                ("restricted_spdx", Some("Example-1.0")),
            ]
        );
        assert!(licences.unread[0].detail.contains("accept-twice"));
        assert!(licences.unread[1].detail.contains("place_confirmed"));
        assert!(licences.unread[2].detail.contains("field-of-use"));

        // A restriction whose class was left out finds no class: fail-closed, for it alone.
        assert!(licences.class_of(Restriction::RevenueCapped).is_none());
        assert!(licences.class_of(Restriction::Territorial).is_none());
        assert!(licences.unread_class("revenue-capped").is_some());
        assert!(licences.unread_class("non-commercial").is_none());
        assert_eq!(
            licences.class_of(Restriction::NonCommercial).unwrap().ui,
            LicenceUi::OffByDefault
        );
        assert_eq!(
            licences.class_of(Restriction::Copyleft).unwrap().ui,
            LicenceUi::Notice
        );
    }

    #[test]
    fn a_licences_block_that_is_not_the_shape_is_still_refused_whole() {
        // Leaving a row out is for a row. A list that is no list, and a member outside the two
        // lists that does not read, are the block's own, and the block is unreadable as before.
        let mut not_a_list = nine_classes();
        not_a_list["classes"] = serde_json::json!("nine of them");
        assert!(LicencesPolicy::from_open(&serde_json::from_value(not_a_list).unwrap()).is_err());

        let mut no_review = nine_classes();
        no_review["reviewed"] = serde_json::json!("yesterday");
        assert!(LicencesPolicy::from_open(&serde_json::from_value(no_review).unwrap()).is_err());
    }

    #[test]
    fn a_number_that_is_not_stated_stays_absent() {
        let block: Open = serde_json::from_value(serde_json::json!({
            "sources": [{ "url": "https://example.org/x", "read": "2026-11-13" }],
            "reviewed": "2026-11-13"
        }))
        .unwrap();
        let thresholds = ThresholdsPolicy::from_open(&block).unwrap();
        assert_eq!(thresholds.headroom, None);
        assert_eq!(thresholds.large_download_bytes, None);
        assert_eq!(thresholds.tuning, None);

        // A release from before the ladder was data: it has none, and none is assumed.
        let block: Open = serde_json::from_value(serde_json::json!({
            "intents": [{ "id": "balanced", "preference": 0.5 }],
            "sources": [{ "url": "https://example.org/x", "read": "2026-11-13" }],
            "reviewed": "2026-11-13"
        }))
        .unwrap();
        let intents = IntentsPolicy::from_open(&block).unwrap();
        assert_eq!(intents.quant_ladder.len(), 0);
        assert_eq!(intents.intents[0].weights, None);
        assert_eq!(intents.intents[0].min_context, None);
    }

    #[test]
    fn an_intent_the_schema_does_not_know_is_left_out_and_said() {
        let block: Open = serde_json::from_value(serde_json::json!({
            "intents": [{ "id": "quickest", "preference": 0.0 },
                        { "id": "balanced", "preference": 0.5 }],
            "sources": [{ "url": "https://example.org/x", "read": "2026-11-13" }],
            "reviewed": "2026-11-13"
        }))
        .unwrap();
        let policy = IntentsPolicy::from_open(&block).unwrap();
        assert_eq!(policy.intents.len(), 1);
        assert!(policy.intent(Intent::Balanced).is_some());
        assert_eq!(policy.unread.len(), 1);
        assert_eq!(policy.unread[0].list, "intents");
        assert_eq!(policy.unread[0].subject.as_deref(), Some("quickest"));
    }

    /// Spec F03, D-F03-60: the published intents policy with one of everything a newer
    /// knowledge base may write in a word this Fire does not know. Each costs what carries it,
    /// and the rest is the policy as it reads without them.
    #[test]
    fn words_from_the_future_in_the_intents_policy_cost_what_carries_them() {
        let index = compiled();
        let published = index.intents.as_ref().unwrap();
        let whole = IntentsPolicy::from_open(published).unwrap();
        assert_eq!(whole.unread, []);

        let mut newer = serde_json::to_value(published).unwrap();
        let intents = newer["intents"].as_array_mut().unwrap();
        let first = intents[0]["id"].as_str().unwrap().to_owned();
        intents[0]["quant_floors"]["gigantic"] = serde_json::json!("Q8_0");
        intents[0]["slots"] = serde_json::json!({
            "smell": { "speed_floor": 1.0 },
            "embeddings": { "speed_floor": 500.0 }
        });
        intents.push(serde_json::json!({ "id": "quickest", "preference": 0.0 }));
        newer["workloads"] = serde_json::json!([
            { "id": "chat", "default": true },
            { "id": "sniffing", "slot": "smell" }
        ]);
        newer["quality"] = serde_json::json!({
            "metrics": { "chat": "score-a", "coding": "score-b" },
            "basis_factors": { "publisher": 0.8, "rumour": 0.1 },
            "retention_metrics": ["score-a", "score-b"],
            "metric_kinds": { "score-a": "higher", "score-b": "lower_on_a_log_scale" }
        });
        let block: Open = serde_json::from_value(newer).unwrap();
        let policy = IntentsPolicy::from_open(&block).unwrap();

        // What was left out, each named once with where it stood.
        let named: Vec<(&str, &str)> = policy
            .unread
            .iter()
            .map(|row| (row.list, row.subject.as_deref().unwrap_or_default()))
            .collect();
        let gigantic = format!("{first}: gigantic");
        let smell = format!("{first}: smell");
        assert_eq!(
            named,
            [
                ("intents.quant_floors", gigantic.as_str()),
                ("intents.slots", smell.as_str()),
                ("intents", "quickest"),
                ("workloads", "sniffing"),
                ("quality.basis_factors", "rumour"),
                ("quality.metric_kinds", "score-b"),
            ]
        );

        // Every intent this Fire knows reads as it does without the words, but for the one
        // slot the first gained.
        assert_eq!(policy.intents.len(), whole.intents.len());
        for (read, published) in policy.intents.iter().zip(&whole.intents) {
            assert_eq!(read.id, published.id);
            assert_eq!(read.quant_floors, published.quant_floors);
            assert_eq!(read.min_context, published.min_context);
            assert_eq!(read.weights, published.weights);
        }
        assert_eq!(
            policy.intents[0].slots.keys().copied().collect::<Vec<_>>(),
            [Slot::Embeddings]
        );
        assert_eq!(policy.quant_ladder, whole.quant_ladder);

        // A workload for a slot this Fire has no word for is not there, and is no text workload.
        assert_eq!(policy.workloads.len(), 1);
        assert_eq!(policy.workloads[0].id, "chat");

        // The metric whose kind does not read is used nowhere: not compared as "higher".
        let quality = policy.quality.as_ref().unwrap();
        assert_eq!(quality.metrics.len(), 1);
        assert_eq!(quality.metrics["chat"], "score-a");
        assert_eq!(quality.retention_metrics, ["score-a"]);
        assert_eq!(quality.metric_kinds.len(), 1);
        assert_eq!(quality.metric_kinds["score-a"], MetricKind::Higher);
        assert_eq!(quality.basis_factors.len(), 1);
        assert_eq!(quality.basis_factors[&QualityBasis::Publisher], 0.8);
    }

    #[test]
    fn an_intents_block_that_is_not_the_shape_is_still_refused_whole() {
        let mut not_a_list = serde_json::to_value(compiled().intents.as_ref().unwrap()).unwrap();
        not_a_list["intents"] = serde_json::json!("five of them");
        assert!(IntentsPolicy::from_open(&serde_json::from_value(not_a_list).unwrap()).is_err());
    }

    #[test]
    fn an_intent_states_each_slots_floor_cap_and_task_and_a_workload_its_slot() {
        let intents = IntentsPolicy::from_open(
            &serde_json::from_value(serde_json::json!({
                "intents": [{
                    "id": "balanced", "preference": 0.5,
                    "slots": {
                        "embeddings": { "speed_floor": 500.0, "speed_cap": 20000.0,
                                        "task": "retrieval" },
                        "stt": { "speed_floor": 0.5, "speed_cap": 0.05,
                                 "task": "transcription" },
                        "image": { "speed_floor": 120.0 }
                    }
                }],
                "workloads": [{ "id": "chat", "default": true },
                              { "id": "index", "slot": "embeddings", "sequences": 4 }],
                "quality": { "metrics": { "transcription": "wer-en" },
                             "metric_kinds": { "wer-en": "complement_of_100",
                                               "mmlu": "higher" } },
                "sources": [], "reviewed": "2026-11-17"
            }))
            .unwrap(),
        )
        .unwrap();
        let balanced = &intents.intents[0];
        assert_eq!(balanced.slots[&Slot::Stt].speed_floor, Some(0.5));
        assert_eq!(balanced.slots[&Slot::Image].task, None);
        assert!(!balanced.slots.contains_key(&Slot::Text));
        assert_eq!(intents.workloads[0].slot, None);
        assert_eq!(intents.workloads[1].slot, Some(Slot::Embeddings));
        let quality = intents.quality.as_ref().unwrap();
        assert_eq!(quality.metric_kinds["wer-en"], MetricKind::ComplementOf100);
        assert!(balanced.extra.is_empty() && intents.workloads[1].extra.is_empty());
    }

    #[test]
    fn the_residency_policy_reads_as_the_knowledge_base_writes_it() {
        let block = serde_json::from_value(serde_json::json!({
            "rules": [
                { "id": "medium",
                  "when": { "fact": "summary.usable_model_memory_gib", "gte": 16.0 },
                  "resident": ["text", "embeddings"],
                  "on_demand": ["rerank", "stt", "tts", "image", "video", "realtime"],
                  "idle_unload_s": 600 },
                { "id": "small", "when": { "fact": "memory.total_bytes", "exists": true },
                  "resident": ["text"],
                  "on_demand": ["embeddings", "rerank", "stt", "tts", "image", "video",
                                "realtime"] }
            ],
            "sources": [], "reviewed": "2026-11-17"
        }))
        .unwrap();
        let policy = ResidencyPolicy::from_open(&block).unwrap();
        assert_eq!(policy.rules[0].id, "medium");
        assert_eq!(policy.rules[0].resident, vec![Slot::Text, Slot::Embeddings]);
        assert_eq!(policy.rules[1].idle_unload_s, None);
        assert_eq!(
            serde_json::to_value(&policy).unwrap(),
            serde_json::to_value(&block).unwrap()
        );
    }

    /// A-F06-55's second half (D-F06-94): the label is the first entry whose `below` the share
    /// is under, the last takes the rest, and a release without the list gives none.
    #[test]
    fn a_share_gets_the_first_label_it_is_below_and_the_last_takes_the_rest() {
        let block = serde_json::from_value(serde_json::json!({
            "fill_labels": [
                { "id": "room", "below": 0.70 },
                { "id": "snug", "below": 0.90 },
                { "id": "tight" }
            ],
            "sources": [], "reviewed": "2026-11-20"
        }))
        .unwrap();
        let policy = ThresholdsPolicy::from_open(&block).unwrap();
        assert_eq!(policy.fill_labels.len(), 3);
        assert!(
            !policy.extra.contains_key("fill_labels"),
            "read, not kept unread"
        );
        assert_eq!(policy.fill_label(0.65), Some("room"));
        assert_eq!(
            policy.fill_label(0.70),
            Some("snug"),
            "a bound is the next word's"
        );
        assert_eq!(policy.fill_label(0.80), Some("snug"));
        assert_eq!(policy.fill_label(0.95), Some("tight"));
        assert_eq!(policy.fill_label(1.0), Some("tight"));
        assert_eq!(policy.fill_label(f64::NAN), None);
        assert_eq!(
            serde_json::to_value(&policy).unwrap(),
            serde_json::to_value(&block).unwrap()
        );

        // A release that states no labels: a share, and no word for it.
        let none = ThresholdsPolicy::from_open(
            &serde_json::from_value(serde_json::json!({ "sources": [], "reviewed": "2026-11-20" }))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(none.fill_label(0.5), None);

        // A list whose last entry states a bound gives no word above it, never a wrong one.
        let open_ended = ThresholdsPolicy::from_open(
            &serde_json::from_value(serde_json::json!({
                "fill_labels": [{ "id": "room", "below": 0.5 }],
                "sources": [], "reviewed": "2026-11-20"
            }))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(open_ended.fill_label(0.4), Some("room"));
        assert_eq!(open_ended.fill_label(0.6), None);
    }
}
