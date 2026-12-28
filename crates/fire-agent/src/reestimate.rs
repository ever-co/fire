// SPDX-License-Identifier: Apache-2.0
//! A slot ranked again with what is known now, and the band a person approved (spec F09, §23:
//! D-F09-160, D-F09-161, D-F09-164, D-F09-166).
//!
//! A plan is approved on its review, and the review shows of each slot's choice three figures a
//! person reads as promises: how fast, how long a context, how much memory where. This module
//! ranks a slot again exactly as the plan ranked it — the one composition of the estimator's
//! question, the same reservations — with the calibration as it is now and, when a start was
//! refused for memory, with the room on the refused device limited to what was free; and it
//! says whether the same choice is still within what was shown. It writes nothing and carries
//! nothing out: the run decides what follows.

use std::collections::BTreeMap;

use fire_types::kb::{MemoryPool, Slot};
use fire_types::service::{ClaimedMemory, MemoryClaim};
use fire_types::{
    Intent, JournalKind, JournalRecord, Object, RAM_DEVICE, RankedCandidate, Residency,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::board::candidate_id;
use crate::plan::{Ranked, Review};
use crate::ports::{Knowledge, Planner};
use crate::residency::{ranking_order, reserved_for};
use crate::validate::Constraints;

/// The code of the note the checkpoint writes (D-F09-162).
pub const REESTIMATE: &str = "reestimate";
/// The code of the note that answers a start refused for memory (D-F09-164).
pub const PLACEMENT: &str = "placement";

/// Why a re-estimate left the band (D-F09-160), in the order of the decision's table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Moved {
    /// The slot's figure is worse than the worse end of the range shown.
    FigureWorse,
    /// The context is shorter than the one shown.
    ContextShorter,
    /// The claim on a device is larger than the one shown there.
    ClaimLarger,
    /// The candidate is no longer ranked.
    KeptOut,
}

impl Moved {
    /// The code as a note writes it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FigureWorse => "FIGURE_WORSE",
            Self::ContextShorter => "CONTEXT_SHORTER",
            Self::ClaimLarger => "CLAIM_LARGER",
            Self::KeptOut => "KEPT_OUT",
        }
    }
}

/// The figures of one estimate of a slot's choice (D-F09-166). Every member is absent where the
/// estimate does not state it, and absent is never nought.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Figures {
    /// The figure's metric: `tg_tps` for `text`, the slot's own for the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<String>,
    /// The low end of its range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low: Option<f64>,
    /// Its middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mid: Option<f64>,
    /// The high end of its range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high: Option<f64>,
    /// Whether a higher figure is better. Absent with the figure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub higher_is_better: Option<bool>,
    /// The context one sequence is served with, in tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// How many of the model's layers are on the best device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers_on_device: Option<u32>,
    /// How many layers the model has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<u32>,
    /// What the instance holds on each device.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claim: Vec<ClaimedMemory>,
}

impl Figures {
    /// The figures a ranked candidate states.
    pub fn of(ranked: &RankedCandidate) -> Self {
        let (metric, range, higher) = match (&ranked.speed, &ranked.estimate) {
            (Some(speed), _) => (Some("tg_tps".to_owned()), Some(speed.tg_tps), Some(true)),
            (None, Some(estimate)) => (
                Some(estimate.metric.as_str().to_owned()),
                Some(estimate.figure),
                Some(estimate.metric.higher_is_better()),
            ),
            (None, None) => (None, None, None),
        };
        Self {
            metric,
            low: range.map(|range| range.low),
            mid: range.map(|range| range.mid),
            high: range.map(|range| range.high),
            higher_is_better: higher,
            context: ranked.memory.context,
            layers_on_device: ranked.memory.layers_on_best_device,
            layers: ranked.memory.layers,
            claim: ranked
                .memory
                .claim()
                .map(|claim| claim.0)
                .unwrap_or_default(),
        }
    }

    /// The bytes held on `device`, nought where nothing is.
    fn on(&self, device: &str) -> u64 {
        self.claim
            .iter()
            .filter(|held| held.device == device)
            .map(|held| held.bytes)
            .sum()
    }

    /// The figure as a person reads it: a range, or one number where the two ends are one.
    pub fn range_text(&self) -> Option<String> {
        let (low, high) = (self.low?, self.high?);
        Some(if (high - low).abs() < f64::EPSILON {
            number(low)
        } else {
            format!("{}–{}", number(low), number(high))
        })
    }
}

/// A figure, at the precision a person reads it.
pub fn number(value: f64) -> String {
    if value >= 100.0 {
        format!("{value:.0}")
    } else if value >= 10.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    }
}

/// The codes of D-F09-160 that apply to `now`, the re-estimate of the choice `approved`. Empty:
/// it is within the band. `None` for `now`: the candidate is no longer ranked.
pub fn band(approved: &RankedCandidate, now: Option<&RankedCandidate>) -> Vec<Moved> {
    let Some(now) = now else {
        return vec![Moved::KeptOut];
    };
    let (before, after) = (Figures::of(approved), Figures::of(now));
    let mut moved = Vec::new();
    let worse = match (before.low, before.high, after.mid, before.higher_is_better) {
        (Some(low), _, Some(mid), Some(true)) => mid < low,
        (_, Some(high), Some(mid), Some(false)) => mid > high,
        _ => false,
    };
    if worse && before.metric == after.metric {
        moved.push(Moved::FigureWorse);
    }
    if let (Some(shown), Some(held)) = (before.context, after.context)
        && held < shown
    {
        moved.push(Moved::ContextShorter);
    }
    // What is taken off a card is held in system memory, which the start checks against what is
    // free: system memory is not compared when the re-estimate holds less on a card.
    let off_a_card = before
        .claim
        .iter()
        .any(|held| held.pool == MemoryPool::Vram && after.on(&held.device) < held.bytes);
    let larger = after.claim.iter().any(|held| {
        let exempt = held.pool == MemoryPool::Ram && off_a_card;
        !exempt && after.on(&held.device) > before.on(&held.device)
    });
    if larger {
        moved.push(Moved::ClaimLarger);
    }
    moved
}

/// The room a start refused for memory leaves on one device (D-F09-164): what the system said
/// was free there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    /// The device: `ram`, or a card's stable id.
    pub device: String,
    /// What was free there, in bytes.
    pub available_bytes: u64,
}

/// What the re-estimate of one slot came to (D-F09-161).
#[derive(Debug, Clone, PartialEq)]
pub struct Reestimate {
    /// The slot.
    pub slot: String,
    /// The candidate the review chose for it.
    pub candidate: String,
    /// The figures the review showed.
    pub before: Figures,
    /// The figures of the same candidate now. Absent: it is no longer ranked.
    pub after: Option<Figures>,
    /// What left the band. Empty: it is within.
    pub moved: Vec<Moved>,
    /// The codes of the reasons it is kept out, when it is.
    pub kept_out: Vec<String>,
    /// The same candidate as the estimator ranks it now. Absent with `after`.
    pub now: Option<RankedCandidate>,
}

impl Reestimate {
    /// Whether it is within the band the review showed.
    pub fn within(&self) -> bool {
        self.moved.is_empty()
    }

    /// Whether any figure differs from the ones the review showed.
    pub fn changed(&self) -> bool {
        self.after.as_ref() != Some(&self.before)
    }

    /// The members of a note that says it (D-F09-166), under `code`.
    pub fn outputs(&self, code: &str) -> Object {
        let mut outputs = Object::new();
        let mut put = |name: &str, value: Value| {
            outputs.insert(name.to_owned(), value);
        };
        put("code", Value::from(code));
        put("slot", Value::from(self.slot.as_str()));
        put("candidate", Value::from(self.candidate.as_str()));
        put("within", Value::Bool(self.within()));
        put(
            "before",
            serde_json::to_value(&self.before).unwrap_or_default(),
        );
        if let Some(after) = &self.after {
            put("after", serde_json::to_value(after).unwrap_or_default());
        }
        if !self.moved.is_empty() {
            put(
                "moved",
                Value::from(
                    self.moved
                        .iter()
                        .map(|moved| moved.as_str())
                        .collect::<Vec<_>>(),
                ),
            );
        }
        if !self.kept_out.is_empty() {
            put("kept_out", Value::from(self.kept_out.clone()));
        }
        outputs
    }

    /// The figure the review showed, with its unit: "18–26 tokens a second". `None`: it showed
    /// none.
    pub fn shown_text(&self) -> Option<String> {
        let shown = self.before.range_text()?;
        Some(with_unit(&shown, self.before.metric.as_deref()))
    }

    /// The figure expected now, with its unit: "9.40 tokens a second". `None`: there is none.
    pub fn now_text(&self) -> Option<String> {
        let after = self.after.as_ref()?;
        Some(with_unit(&number(after.mid?), after.metric.as_deref()))
    }

    /// The sentence of the figure, before and after: "18–26 tokens a second was shown, 9.40 is
    /// expected now". `None`: the review showed no figure.
    pub fn figure_sentence(&self) -> Option<String> {
        let shown = self.shown_text()?;
        let now = self
            .after
            .as_ref()
            .and_then(|after| after.mid)
            .map_or_else(|| "none".to_owned(), number);
        Some(format!("{shown} was shown, {now} is expected now"))
    }

    /// One sentence that says what moved, made from the figures alone (D-F09-166).
    pub fn sentence(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        for moved in &self.moved {
            match moved {
                Moved::FigureWorse => {
                    if let Some(figure) = self.figure_sentence() {
                        parts.push(figure);
                    }
                }
                Moved::ContextShorter => {
                    if let (Some(before), Some(after)) = (
                        self.before.context,
                        self.after.as_ref().and_then(|after| after.context),
                    ) {
                        parts.push(format!(
                            "a context of {before} tokens was shown, {after} fits now"
                        ));
                    }
                }
                Moved::ClaimLarger => {
                    let larger: Vec<String> = self
                        .after
                        .iter()
                        .flat_map(|after| &after.claim)
                        .filter(|held| held.bytes > self.before.on(&held.device))
                        .map(|held| {
                            format!(
                                "{} on {} where {} was shown",
                                bytes(held.bytes),
                                held.device,
                                bytes(self.before.on(&held.device))
                            )
                        })
                        .collect();
                    if !larger.is_empty() {
                        parts.push(format!("it holds {}", larger.join(" and ")));
                    }
                }
                Moved::KeptOut => parts.push(if self.kept_out.is_empty() {
                    "the model is no longer ranked".to_owned()
                } else {
                    format!("the model is kept out ({})", self.kept_out.join(", "))
                }),
            }
        }
        if parts.is_empty()
            && let Some(figure) = self.figure_sentence()
        {
            parts.push(figure);
        }
        parts.join("; ")
    }
}

/// A figure with the unit of its metric, as a person reads it.
fn with_unit(figure: &str, metric: Option<&str>) -> String {
    let unit = match metric {
        Some("tg_tps") => "tokens a second",
        Some("emb_tps") => "tokens a second embedded",
        Some("asr_rtf" | "tts_rtf") => "times real time",
        Some("img_s" | "vid_s") => "seconds",
        Some("tts_ttfa_ms") => "milliseconds",
        Some(other) => other,
        None => return figure.to_owned(),
    };
    format!("{figure} {unit}")
}

/// Bytes as a person reads them, in gigabytes (10⁹).
pub fn bytes(value: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let gigabytes = value as f64 / 1e9;
    format!("{gigabytes:.1} GB")
}

/// What a plan was ranked with, which a re-estimate ranks with again (D-F09-161): the intent,
/// each slot's choice in the order the slots were planned, the plan's residency and the run's
/// constraints (its workload, its licence).
#[derive(Debug, Clone, Copy)]
pub struct Planned<'r> {
    /// The intent the plan serves.
    pub intent: Intent,
    /// Each slot that has a choice, with it, in the order the slots were planned.
    pub choices: &'r [(String, Ranked)],
    /// The plan's residency (D-F09-95).
    pub residency: &'r Residency,
    /// The run's constraints.
    pub constraints: &'r Constraints,
}

/// Each slot of a review that has a choice, with it, in the review's order: what [`Planned`]
/// holds.
pub fn choices_of(review: &Review) -> Vec<(String, Ranked)> {
    review
        .slots
        .iter()
        .filter_map(|held| Some((held.slot.clone(), held.chosen.clone()?)))
        .collect()
}

/// The slot `slot` ranked again as the plan ranked it (D-F09-161): its intent, the run's
/// constraints, the claims of the slots planned before it reserved as planning reserved them
/// under the plan's residency, and — for a start refused for memory — the room on the refused
/// device limited to what was free (D-F09-164). `planner` ranks with what is known now.
/// `None`: the plan holds no choice for the slot.
pub fn reestimate(
    planner: &dyn Planner,
    knowledge: &dyn Knowledge,
    made: &Planned<'_>,
    slot: &str,
    room: Option<&Room>,
) -> Option<Reestimate> {
    let chosen = made
        .choices
        .iter()
        .find(|(held, _)| held == slot)
        .map(|(_, chosen)| chosen)?;
    let kind: Slot = serde_json::from_value(Value::from(slot)).ok()?;
    let names: Vec<String> = made.choices.iter().map(|(held, _)| held.clone()).collect();
    let order = ranking_order(made.residency, &names);
    let claims: BTreeMap<String, MemoryClaim> = made
        .choices
        .iter()
        .filter_map(|(held, chosen)| Some((held.clone(), chosen.ranked.memory.claim()?)))
        .collect();
    let mut ask = crate::ranking::rank_request(knowledge, made.intent, kind, made.constraints);
    if kind == Slot::Text {
        ask.reviewed_context = chosen.ranked.memory.context;
    }
    ask.reserved = reserved_for(slot, made.residency, &order, &claims);
    if let Some(room) = room {
        limit(&mut ask.reserved, &chosen.ranked, room);
    }
    let ranking = planner.rank(&ask);
    let now = ranking
        .ranked
        .iter()
        .find(|ranked| candidate_id(&ranked.candidate) == chosen.id)
        .cloned();
    let kept_out = if now.is_some() {
        Vec::new()
    } else {
        ranking
            .filtered
            .iter()
            .find(|filtered| candidate_id(&filtered.candidate) == chosen.id)
            .map(|filtered| {
                filtered
                    .reasons
                    .iter()
                    .filter_map(|reason| {
                        serde_json::to_value(reason.code)
                            .ok()
                            .and_then(|code| code.as_str().map(str::to_owned))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    Some(Reestimate {
        slot: slot.to_owned(),
        candidate: chosen.id.clone(),
        before: Figures::of(&chosen.ranked),
        after: now.as_ref().map(Figures::of),
        moved: band(&chosen.ranked, now.as_ref()),
        kept_out,
        now,
    })
}

// ── what the journal says of it ──────────────────────────────────────────────

fn is_note(line: &JournalRecord, code: &str) -> bool {
    line.kind == JournalKind::Note && line.outputs.get("code").and_then(Value::as_str) == Some(code)
}

fn within(line: &JournalRecord) -> bool {
    line.outputs.get("within") == Some(&Value::Bool(true))
}

/// Whether the checkpoint sent the run back to its review (D-F09-162): a `reestimate` note that
/// is not within the band. Such a run is not carried on.
pub fn sent_back(journal: &[JournalRecord]) -> bool {
    journal
        .iter()
        .any(|line| is_note(line, REESTIMATE) && !within(line))
}

/// The placements the run took (D-F09-164), by slot, the later standing over the earlier: the
/// candidate as it was ranked on what was free, from each `placement` note within the band.
pub fn placed(journal: &[JournalRecord]) -> BTreeMap<String, RankedCandidate> {
    let mut found = BTreeMap::new();
    for line in journal
        .iter()
        .filter(|line| is_note(line, PLACEMENT) && within(line))
    {
        let slot = line.outputs.get("slot").and_then(Value::as_str);
        let taken = line
            .outputs
            .get("taken")
            .and_then(|taken| serde_json::from_value::<RankedCandidate>(taken.clone()).ok());
        if let (Some(slot), Some(taken)) = (slot, taken) {
            found.insert(slot.to_owned(), taken);
        }
    }
    found
}

/// How many times the run answered a refusal for memory of `slot` (D-F09-164): its `placement`
/// notes, whatever they came to.
pub fn placements_of(journal: &[JournalRecord], slot: &str) -> u32 {
    let count = journal
        .iter()
        .filter(|line| {
            is_note(line, PLACEMENT)
                && line.outputs.get("slot").and_then(Value::as_str) == Some(slot)
        })
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The review with each placement the run took in the place of its slot's choice (D-F09-164):
/// what the list is resolved from, what `BENCH` states as the estimate and what the run
/// re-estimates from. The review a person read is not changed on disk.
pub fn with_placements(review: &Review, placed: &BTreeMap<String, RankedCandidate>) -> Review {
    let mut review = review.clone();
    for slot in &mut review.slots {
        if let (Some(taken), Some(chosen)) = (placed.get(&slot.slot), slot.chosen.as_mut()) {
            chosen.ranked = taken.clone();
        }
    }
    review
}

/// Raises what is reserved on the refused device to its usable memory less what was free, so
/// that the estimator places the slot in the room the system said there is (D-F09-164). For
/// `ram`, the device is the plan's entry in system memory, or the one in unified memory where the
/// plan has no other.
fn limit(reserved: &mut Vec<MemoryClaim>, approved: &RankedCandidate, room: &Room) {
    let devices = &approved.memory.devices;
    let target = if room.device == RAM_DEVICE {
        devices
            .iter()
            .find(|device| device.pool == MemoryPool::Ram)
            .or_else(|| {
                devices
                    .iter()
                    .find(|device| device.pool == MemoryPool::Unified)
            })
    } else {
        devices.iter().find(|device| device.device == room.device)
    };
    let Some(target) = target else {
        return;
    };
    let wanted = target.usable_bytes().saturating_sub(room.available_bytes);
    let held: u64 = reserved
        .iter()
        .flat_map(|claim| &claim.0)
        .filter(|claimed| claimed.device == target.device)
        .map(|claimed| claimed.bytes)
        .sum();
    if wanted > held {
        reserved.push(MemoryClaim(vec![ClaimedMemory {
            device: target.device.clone(),
            pool: target.pool,
            bytes: wanted - held,
            floor: None,
        }]));
    }
}

#[cfg(test)]
mod tests {
    use fire_types::estimate::{
        DeviceMemory, MemoryPlan, PlacementKind, SpeedEstimate, SpeedRange,
    };
    use fire_types::kb::MemoryPool;

    use super::{Moved, band};

    fn device(id: &str, pool: MemoryPool, bytes: u64) -> DeviceMemory {
        DeviceMemory {
            device: id.to_owned(),
            pool,
            budget_bytes: 16_000_000_000,
            headroom_bytes: 1_000_000_000,
            weights_bytes: bytes,
            kv_bytes: 0,
            state_bytes: 0,
            buffers_bytes: None,
            working_set_bytes: None,
            planned_bytes: bytes,
            spare_bytes: 0,
            fill: None,
            floor: None,
        }
    }

    fn ranked(mid: f64, context: u64, devices: Vec<DeviceMemory>) -> fire_types::RankedCandidate {
        let mut candidate =
            crate::testing::ranking_for("text", &[("one", 100, 200)], &[]).ranked[0].clone();
        candidate.memory = MemoryPlan {
            placement: PlacementKind::Full,
            context: Some(context),
            context_native: Some(context),
            layers: Some(32),
            layers_on_best_device: Some(32),
            sequences: Some(1),
            total_bytes: devices.iter().map(|held| held.planned_bytes).sum(),
            devices,
            buffers: Vec::new(),
            notes: Vec::new(),
            working_set: Vec::new(),
        };
        candidate.speed = Some(SpeedEstimate {
            level: fire_types::EvidenceLevel::Prior,
            tg_tps: SpeedRange {
                low: mid * 0.8,
                mid,
                high: mid * 1.2,
            },
            depth: 0,
            basis: Vec::new(),
        });
        candidate
    }

    #[test]
    fn the_band_is_what_was_shown_and_good_news_stays_within_it() {
        let shown = ranked(20.0, 4096, vec![device("gpu-0", MemoryPool::Vram, 6)]);
        // The same figures: within, unchanged.
        assert_eq!(band(&shown, Some(&shown)), [] as [Moved; 0]);
        // Inside the range, faster, a longer context, a smaller claim: within.
        let better = ranked(40.0, 8192, vec![device("gpu-0", MemoryPool::Vram, 5)]);
        assert_eq!(band(&shown, Some(&better)), [] as [Moved; 0]);
        let inside = ranked(16.5, 4096, vec![device("gpu-0", MemoryPool::Vram, 6)]);
        assert_eq!(band(&shown, Some(&inside)), [] as [Moved; 0]);
        // Below the low end (16): worse.
        let slower = ranked(9.4, 4096, vec![device("gpu-0", MemoryPool::Vram, 6)]);
        assert_eq!(band(&shown, Some(&slower)), [Moved::FigureWorse]);
        // A shorter context, a larger claim on the card.
        let shorter = ranked(20.0, 2048, vec![device("gpu-0", MemoryPool::Vram, 7)]);
        assert_eq!(
            band(&shown, Some(&shorter)),
            [Moved::ContextShorter, Moved::ClaimLarger]
        );
        // Gone from the ranking.
        assert_eq!(band(&shown, None), [Moved::KeptOut]);
    }

    #[test]
    fn what_is_taken_off_a_card_may_be_held_in_system_memory() {
        let shown = ranked(
            20.0,
            4096,
            vec![
                device("gpu-0", MemoryPool::Vram, 6),
                device("ram", MemoryPool::Ram, 1),
            ],
        );
        let split = ranked(
            17.0,
            4096,
            vec![
                device("gpu-0", MemoryPool::Vram, 4),
                device("ram", MemoryPool::Ram, 3),
            ],
        );
        assert_eq!(band(&shown, Some(&split)), [] as [Moved; 0]);
        // More in system memory with nothing taken off the card is larger.
        let more = ranked(
            20.0,
            4096,
            vec![
                device("gpu-0", MemoryPool::Vram, 6),
                device("ram", MemoryPool::Ram, 3),
            ],
        );
        assert_eq!(band(&shown, Some(&more)), [Moved::ClaimLarger]);
    }
}
