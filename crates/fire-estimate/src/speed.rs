// SPDX-License-Identifier: Apache-2.0
//! The speed estimator at the `prior` level (spec F06, D-F06-14 to D-F06-17).
//!
//! Generation is bound by memory: each token reads the weights it passes through once, so its
//! time is those bytes over the bandwidth the read achieves. The bytes are the catalog's and the
//! model entry's; the achieved bandwidth is a row of the knowledge base's prior table, sometimes
//! as a fraction of a bandwidth the probe reports. This module is the division, and it knows no
//! bandwidth, no fraction and no factor of its own.
//!
//! The answer is always a range with its level and with the prior it rests on — the row's id,
//! how many measured rows stand behind it and whether it is a proposal. When no row applies
//! there is no answer: the candidate is kept out with a code, and no neighbouring row is borrowed.

use fire_kb::{Context, Facts, evaluate};
use fire_types::kb::bench::{RowCoefficientPriors, RowCoefficients, RowMeasurement, TestKind};
use fire_types::kb::{
    Backend, MemoryPool, ModelParams, PriorBasis, PriorCoefficient, SpeedPrior, Spread,
};
use fire_types::{
    DeviceMemory, EvidenceLevel, PriorSource, Reason, ReasonCode, ScaleOf, ScaleRatio, SlotBasis,
    SlotEstimate, SpeedBasis, SpeedEstimate, SpeedRange, TokenOverhead,
};

use crate::facts::number;
use crate::text::place;

/// The bytes in a gigabyte, the unit the probe and the prior table state bandwidth in.
const BYTES_PER_GB: f64 = 1_000_000_000.0;

/// The milliseconds in a second: the fixed cost per token is stated in the one and the time of a
/// token is worked out in the other.
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

/// The version of this module's arithmetic (D-F06-14 … D-F06-17): what a row's coefficients
/// and its `estimate_at_time` say they were made with (spec F06, D-F06-91; F18, D-F18-45). It
/// rises when the arithmetic changes, and the knowledge base pools only the version its policy
/// names.
pub const ESTIMATOR_VERSION: u32 = 1;

/// An estimate, and what a reader must know about it.
pub type Estimated = (SpeedEstimate, Vec<Reason>);

/// Estimates generation speed at an empty context for one placement.
///
/// For each device that holds weights, the achieved bandwidth is the **first** row of the table,
/// in the table's own order, that states one (`achieved_gbps`, or `bandwidth_fraction` of the
/// fact it names in `of`) and applies: the candidate's backend is among the row's, the row's
/// pool is the device's, and its `when` holds over `facts`. A mixture of experts reads its active
/// share of the file per token, and its bandwidth is scaled by the first `moe_factor` row that
/// applies.
///
/// A model held whole on one device also pays a fixed cost per token, laid on as a correction
/// around the size the bandwidth rows were derived at, from the first `token_overhead_ms` row that
/// applies (spec F06, D-F06-92). A model split between two devices is estimated as before.
///
/// `facts` are the machine's facts, the derived summary and the candidate, as one source.
///
/// # Errors
///
/// [`ReasonCode::NoSpeedPrior`] when no row applies to a device that holds weights, or the model
/// is a mixture of experts and no factor applies; [`ReasonCode::BandwidthUnknown`] when the row
/// that applies is a fraction of a fact this profile does not carry.
pub fn estimate_speed(
    params: ModelParams,
    backend: Option<Backend>,
    devices: &[DeviceMemory],
    facts: &dyn Facts,
    priors: &[SpeedPrior],
) -> Result<Estimated, Vec<Reason>> {
    let share = active_share(params);
    let mut basis = Vec::new();
    let mut notes = Vec::new();
    let mut reasons = Vec::new();
    // Seconds per token at the slow end, in the middle and at the fast end.
    let (mut slow, mut middle, mut fast) = (0.0_f64, 0.0_f64, 0.0_f64);

    let holding: Vec<&DeviceMemory> = devices
        .iter()
        .filter(|device| device.weights_bytes > 0)
        .collect();
    // A model held whole in one pool pays the fixed cost per token (D-F06-92); a split does not.
    let held_whole = holding.len() == 1;
    for device in holding {
        let looking = Looking {
            device,
            backend,
            facts,
            priors,
        };
        let found = match looking.bandwidth(params.moe) {
            Ok(found) => found,
            Err(reason) => {
                reasons.push(reason);
                continue;
            }
        };
        let bytes = bytes_per_token(device.weights_bytes, share);
        // The prompt row that applies here, recorded for the row's coefficients (D-F06-91):
        // the same lookup, never an estimate of its own.
        let pp = looking.first(&[PriorCoefficient::PpReferenceTps], device.pool);
        let overhead = held_whole.then(|| looking.overhead(&mut notes)).flatten();
        // The slow end is the low bandwidth; the fast end is the high one.
        let times = overhead.as_ref().map_or_else(
            || Times {
                slow: bytes / found.bytes_per_second.low,
                middle: bytes / found.bytes_per_second.mid,
                fast: bytes / found.bytes_per_second.high,
                capped: false,
                cost: 0.0,
            },
            |overhead| overhead.times(bytes, found.bytes_per_second),
        );
        slow += times.slow;
        middle += times.middle;
        fast += times.fast;
        notes.extend(found.notes(device));
        let rows = std::iter::once(found.prior)
            .chain(found.factor)
            .chain(overhead.as_ref().map(|overhead| overhead.row));
        basis.push(SpeedBasis {
            device: device.device.clone(),
            pool: device.pool,
            prior: found.prior.id.clone(),
            prior_rows: found.prior.rows,
            basis: found.prior.basis,
            spread: found.prior.spread,
            of: found.prior.of.as_ref().map(|path| path.as_str().to_owned()),
            bandwidth_gbps: found.reported_gbps,
            bytes_per_token: whole(bytes),
            moe_prior: found.factor.map(|factor| factor.id.clone()),
            pp_prior: pp
                .filter(|row| row.reference_params_b.is_some())
                .map(|row| row.id.clone()),
            pp_reference_params_b: pp.and_then(|row| row.reference_params_b),
            rests_on: rests_on(rows),
            overhead: overhead.map(|overhead| TokenOverhead {
                prior: overhead.row.id.clone(),
                ms: times.cost * MILLISECONDS_PER_SECOND,
                capped: times.capped,
                reference_gb: overhead.reference / BYTES_PER_GB,
            }),
        });
    }

    if !reasons.is_empty() {
        return Err(reasons);
    }
    if basis.is_empty() || !(slow > 0.0 && middle > 0.0 && fast > 0.0) {
        return Err(vec![Reason::new(
            ReasonCode::NoSpeedPrior,
            "The placement holds no weights on any device, so there is nothing to estimate.",
        )]);
    }

    Ok((
        SpeedEstimate {
            level: EvidenceLevel::Prior,
            tg_tps: SpeedRange {
                low: 1.0 / slow,
                mid: 1.0 / middle,
                high: 1.0 / fast,
            },
            depth: 0,
            basis,
        },
        notes,
    ))
}

/// What one row's measurements imply for the prior table (spec F06, D-F06-91; F18, D-F18-45):
/// this module's division run backwards, over the speed basis the plan showed for the model and
/// the model's parameters. `None` when nothing can be stated: the weights were not on one device,
/// or no figure below can be.
///
/// * `achieved_gbps` — the `tg` measurement at no depth times the basis' bytes per token, over
///   10⁹; not for a mixture of experts, whose factor and bandwidth one row cannot tell apart.
/// * `bandwidth_fraction` — that over the fact the applying fraction row names, on this machine.
/// * `pp_reference_tps` — the `pp` measurement at no depth times active over the applying prompt
///   row's reference parameters; not for a mixture of experts.
///
/// Each figure stated that a row applied to names that row in `priors`.
pub fn coefficients(
    measurements: &[RowMeasurement],
    speed: &SpeedEstimate,
    params: ModelParams,
) -> Option<RowCoefficients> {
    let [basis] = speed.basis.as_slice() else {
        return None;
    };
    let at_no_depth = |test: TestKind| {
        measurements
            .iter()
            .find(|measurement| {
                measurement.test == test && measurement.depth.is_none_or(|depth| depth == 0)
            })
            .and_then(|measurement| measurement.tps)
            .filter(|tps| tps.is_finite() && *tps > 0.0)
    };
    let moe = params.moe || basis.moe_prior.is_some();
    let mut out = RowCoefficients {
        estimator_version: ESTIMATOR_VERSION,
        pool: basis.pool,
        achieved_gbps: None,
        bandwidth_fraction: None,
        pp_reference_tps: None,
        priors: RowCoefficientPriors::default(),
    };
    // A count of bytes far below where a double stops holding it exactly enough.
    #[allow(clippy::cast_precision_loss)]
    let bytes = basis.bytes_per_token as f64;
    if let Some(tg) = at_no_depth(TestKind::Tg).filter(|_| !moe && bytes > 0.0) {
        let achieved = tg * bytes / BYTES_PER_GB;
        out.achieved_gbps = positive(achieved);
        match (basis.of.as_ref(), basis.bandwidth_gbps) {
            (Some(_), Some(reported)) if reported.is_finite() && reported > 0.0 => {
                out.bandwidth_fraction = positive(achieved / reported);
                if out.bandwidth_fraction.is_some() {
                    out.priors.bandwidth_fraction = Some(basis.prior.clone());
                }
            }
            (Some(_), _) => {}
            (None, _) => {
                if out.achieved_gbps.is_some() {
                    out.priors.achieved_gbps = Some(basis.prior.clone());
                }
            }
        }
    }
    if let (Some(pp), Some(reference), false) =
        (at_no_depth(TestKind::Pp), basis.pp_reference_params_b, moe)
        && reference.is_finite()
        && reference > 0.0
        && params.active_b.is_finite()
        && params.active_b > 0.0
    {
        out.pp_reference_tps = positive(pp * params.active_b / reference);
        if out.pp_reference_tps.is_some() {
            out.priors.pp_reference_tps.clone_from(&basis.pp_prior);
        }
    }
    (out.achieved_gbps.is_some()
        || out.bandwidth_fraction.is_some()
        || out.pp_reference_tps.is_some())
    .then_some(out)
}

/// What the rows a figure rests on rest on, without an address (D-F06-93): each kind each row's
/// neutral references name, once per row, with the row's count of rows.
fn rests_on<'a>(rows: impl Iterator<Item = &'a SpeedPrior>) -> Vec<PriorSource> {
    let mut out: Vec<PriorSource> = Vec::new();
    for row in rows {
        for kind in row.source_kinds() {
            if !out
                .iter()
                .any(|source| source.prior == row.id && source.kind == kind)
            {
                out.push(PriorSource {
                    prior: row.id.clone(),
                    kind: kind.to_owned(),
                    rows: row.rows,
                });
            }
        }
    }
    out
}

/// The time of one token at the three ends of an estimate, in seconds.
struct Times {
    slow: f64,
    middle: f64,
    fast: f64,
    /// Whether the cap decided the fixed cost of the middle figure.
    capped: bool,
    /// The fixed cost laid on the middle figure, in seconds.
    cost: f64,
}

/// A `token_overhead_ms` row that can be laid on an estimate (D-F06-92).
struct Overhead<'a> {
    row: &'a SpeedPrior,
    /// The row's value, low and high ends, in seconds.
    cost: Spread,
    /// The bytes one token reads at which the correction is nought.
    reference: f64,
    /// The largest share of the reference file's own token time the cost may be.
    share: f64,
}

impl<'a> Overhead<'a> {
    /// The row, when it can be used: its reference size above nought, its `max_share` above
    /// nought and below one, and its range usable. Otherwise the note that says it was not laid
    /// on, naming it.
    fn of(row: &'a SpeedPrior, device: &DeviceMemory) -> Result<Self, Reason> {
        let reference = row
            .reference_gb
            .filter(|gb| gb.is_finite() && *gb > 0.0)
            .map(|gb| gb * BYTES_PER_GB);
        let share = row
            .max_share
            .filter(|share| share.is_finite() && *share > 0.0 && *share < 1.0);
        let range = row.range();
        match (reference, share) {
            (Some(reference), Some(share)) if range.is_usable() => Ok(Self {
                row,
                cost: scaled(range, 1.0 / MILLISECONDS_PER_SECOND),
                reference,
                share,
            }),
            _ => Err(Reason::new(
                ReasonCode::OverheadRowUnusable,
                format!(
                    "The fixed cost per token of `{}` is not laid on the estimate in {}: the row \
                     needs a reference size above nought, a `max_share` above nought and below \
                     one and a usable range, and it does not state them all. The estimate is \
                     what the bandwidth alone gives.",
                    row.id,
                    place(&device.device)
                ),
            )),
        }
    }

    /// The time of a token of `bytes` at a bandwidth of `rate` bytes a second, with a fixed cost
    /// of `cost` seconds, capped at the share of the reference file's own time on this device:
    /// `bytes / rate + c × (1 − bytes / reference)`. Because the share is below one, the time
    /// stays above nought at any size. Also the cost laid on, and whether the cap decided it.
    fn time(&self, bytes: f64, rate: f64, cost: f64) -> (f64, f64, bool) {
        let cap = self.share * self.reference / rate;
        let laid = cost.min(cap);
        (
            bytes / rate + laid * (1.0 - bytes / self.reference),
            laid,
            cap < cost,
        )
    }

    /// The three ends: the slow end is the larger time of the row's two ends at the low
    /// bandwidth, the fast end the smaller at the high one, and the middle the row's value at the
    /// middle bandwidth — the widest range the coefficient's two ends allow.
    fn times(&self, bytes: f64, rate: Spread) -> Times {
        let (slow_low, ..) = self.time(bytes, rate.low, self.cost.low);
        let (slow_high, ..) = self.time(bytes, rate.low, self.cost.high);
        let (fast_low, ..) = self.time(bytes, rate.high, self.cost.low);
        let (fast_high, ..) = self.time(bytes, rate.high, self.cost.high);
        let (middle, cost, capped) = self.time(bytes, rate.mid, self.cost.mid);
        Times {
            slow: slow_low.max(slow_high),
            middle,
            fast: fast_low.min(fast_high),
            capped,
            cost,
        }
    }
}

/// `value`, when it is a figure above nought. The row keeps it whole; it is rounded when it
/// leaves the machine (spec F18, D-F18-46).
fn positive(value: f64) -> Option<f64> {
    Some(value).filter(|value| value.is_finite() && *value > 0.0)
}

/// The share of a model's weights one token passes through: all of them for a dense model, the
/// active share for a mixture of experts. Never more than the whole.
fn active_share(params: ModelParams) -> f64 {
    let share = params.active_b / params.total_b;
    if share.is_finite() && share > 0.0 && share < 1.0 {
        share
    } else {
        1.0
    }
}

fn bytes_per_token(weights_bytes: u64, share: f64) -> f64 {
    // A file's size is far below the point where a double stops holding it exactly enough for a
    // speed that is itself a range.
    #[allow(clippy::cast_precision_loss)]
    let bytes = weights_bytes as f64;
    bytes * share
}

fn whole(bytes: f64) -> u64 {
    // Not negative and finite: it is a file size times a share between nought and one.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let whole = bytes.ceil() as u64;
    whole
}

/// The achieved bandwidth on one device, and the rows it came from.
struct Bandwidth<'a> {
    bytes_per_second: Spread,
    prior: &'a SpeedPrior,
    /// The value of the fact a fraction was taken of, in gigabytes per second.
    reported_gbps: Option<f64>,
    factor: Option<&'a SpeedPrior>,
}

impl Bandwidth<'_> {
    /// What a reader must be told about the rows this rests on: a proposal has no measurement
    /// behind it, and a row without a range gives the estimate two ends that are one number.
    fn notes(&self, device: &DeviceMemory) -> Vec<Reason> {
        let mut notes = Vec::new();
        for row in std::iter::once(self.prior).chain(self.factor) {
            if row.basis == PriorBasis::Proposal {
                notes.push(Reason::new(
                    ReasonCode::PriorIsAProposal,
                    format!(
                        "The speed in {} rests on `{}`, which is a proposal: {} measured rows \
                         stand behind it.{}",
                        place(&device.device),
                        row.id,
                        row.rows,
                        row.note
                            .as_ref()
                            .map(|note| format!(" The knowledge base says of it: {note}"))
                            .unwrap_or_default()
                    ),
                ));
            }
            if !row.range().stated {
                notes.push(Reason::new(
                    ReasonCode::SpreadNotStated,
                    format!(
                        "`{}` states no range, so the two ends of the estimate in {} are one \
                         figure and say nothing about how sure it is.",
                        row.id,
                        place(&device.device)
                    ),
                ));
            }
        }
        notes
    }
}

/// One device's lookup in the table.
struct Looking<'a> {
    device: &'a DeviceMemory,
    backend: Option<Backend>,
    facts: &'a dyn Facts,
    priors: &'a [SpeedPrior],
}

impl<'a> Looking<'a> {
    /// The first row of one of `coefficients`, in the table's order, that applies here: its
    /// backends take the candidate's, its pool is this device's, and its `when` holds.
    fn first(&self, coefficients: &[PriorCoefficient], pool: MemoryPool) -> Option<&'a SpeedPrior> {
        let context = Context::default();
        self.priors.iter().find(|prior| {
            coefficients.contains(&prior.coefficient)
                && prior.takes_backend(self.backend)
                && prior.takes_pool(pool)
                && prior
                    .when
                    .as_ref()
                    .is_none_or(|when| evaluate(when, self.facts, &context).holds())
        })
    }

    /// The first `token_overhead_ms` row that applies here, when it can be used; the note that
    /// says it was not laid on when it cannot (D-F06-92).
    fn overhead(&self, notes: &mut Vec<Reason>) -> Option<Overhead<'a>> {
        let row = self.first(&[PriorCoefficient::TokenOverheadMs], self.device.pool)?;
        Overhead::of(row, self.device)
            .map_err(|note| notes.push(note))
            .ok()
    }

    fn bandwidth(&self, moe: bool) -> Result<Bandwidth<'a>, Reason> {
        let device = self.device;
        // Both coefficients state the same thing, one outright and one as a fraction, so they
        // are one family and the table's order decides between them.
        let stating = [
            PriorCoefficient::AchievedGbps,
            PriorCoefficient::BandwidthFraction,
        ];
        let Some(prior) = self.first(&stating, device.pool) else {
            return Err(Reason::new(
                ReasonCode::NoSpeedPrior,
                format!(
                    "No prior of this release applies to {} (`{}` memory{}), so its speed cannot \
                     be estimated. The nearest row is not borrowed.",
                    place(&device.device),
                    device.pool.as_str(),
                    self.backend.map_or_else(
                        || ", no backend stated for the engine".to_owned(),
                        |backend| format!(", backend `{}`", backend.as_str())
                    )
                ),
            ));
        };

        let (gbps, reported_gbps) = if prior.coefficient == PriorCoefficient::BandwidthFraction {
            let reported = prior
                .of
                .as_ref()
                .and_then(|path| number(self.facts, path))
                .filter(|gbps| gbps.is_finite() && *gbps > 0.0);
            let Some(reported) = reported else {
                return Err(Reason::new(
                    ReasonCode::BandwidthUnknown,
                    format!(
                        "The prior `{}` that applies to {} is a fraction of `{}`, which this \
                         profile does not carry. Where that is a measured figure, a full probe \
                         takes it.",
                        prior.id,
                        place(&device.device),
                        prior
                            .of
                            .as_ref()
                            .map_or("a fact it does not name", |path| path.as_str())
                    ),
                ));
            };
            (scaled(prior.range(), reported), Some(reported))
        } else {
            (prior.range(), None)
        };

        let mut found = Bandwidth {
            bytes_per_second: scaled(gbps, BYTES_PER_GB),
            prior,
            reported_gbps,
            factor: None,
        };

        if moe {
            let Some(factor) = self.first(&[PriorCoefficient::MoeFactor], device.pool) else {
                return Err(Reason::new(
                    ReasonCode::NoSpeedPrior,
                    format!(
                        "The model is a mixture of experts, and no prior of this release states \
                         what one achieves of the dense bandwidth in {}.",
                        place(&device.device)
                    ),
                ));
            };
            let by = factor.range();
            found.bytes_per_second = Spread {
                low: found.bytes_per_second.low * by.low,
                mid: found.bytes_per_second.mid * by.mid,
                high: found.bytes_per_second.high * by.high,
                stated: found.bytes_per_second.stated && by.stated,
            };
            found.factor = Some(factor);
        }
        Ok(found)
    }
}

fn scaled(spread: Spread, by: f64) -> Spread {
    Spread {
        low: spread.low * by,
        mid: spread.mid * by,
        high: spread.high * by,
        stated: spread.stated,
    }
}

/// What the notes of a row say that a reader must be told: a proposal, a row with no range.
fn row_notes(row: &SpeedPrior, device: &DeviceMemory, what: &str) -> Vec<Reason> {
    let mut notes = Vec::new();
    if row.basis == PriorBasis::Proposal {
        notes.push(Reason::new(
            ReasonCode::PriorIsAProposal,
            format!(
                "The {what} in {} rests on `{}`, which is a proposal: {} measured rows stand \
                 behind it.{}",
                place(&device.device),
                row.id,
                row.rows,
                row.note
                    .as_ref()
                    .map(|note| format!(" The knowledge base says of it: {note}"))
                    .unwrap_or_default()
            ),
        ));
    }
    if !row.range().stated {
        notes.push(Reason::new(
            ReasonCode::SpreadNotStated,
            format!(
                "`{}` states no range, so the two ends of the {what} in {} are one figure and \
                 say nothing about how sure it is.",
                row.id,
                place(&device.device)
            ),
        ));
    }
    notes
}

/// What a slot's figure is planned at, from the model's entry (spec F06, D-F06-68): the figures
/// a coefficient's ratios compare with the row's references.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PlannedAt {
    /// The model's active parameters, in billions.
    pub active_b: f64,
    /// The pixels of one image or frame: `serving.pixels`, or its width times its height.
    pub pixels: Option<u64>,
    /// The sampling steps: `serving.steps`.
    pub steps: Option<u64>,
    /// The frames of one clip: `serving.frames`.
    pub frames: Option<u64>,
}

/// One coefficient's figure for one device: the row's range times each ratio its references
/// name, turned the way the figure runs.
struct Scaled<'a> {
    range: Spread,
    row: &'a SpeedPrior,
    ratios: Vec<ScaleRatio>,
}

/// The ratios a row's references name (spec F06, D-F06-68): which references a row states is
/// the coefficient's definition in the knowledge base's schema (its D-K07-23), so the row says
/// what it is scaled by, and this multiplies. The figure grows with each ratio where less is
/// better (a time), and shrinks with it where more is (a rate).
fn scale<'a>(
    row: &'a SpeedPrior,
    at: PlannedAt,
    higher_is_better: bool,
    model: &str,
) -> Result<Scaled<'a>, Reason> {
    let missing = |field: &str| {
        Reason::new(
            ReasonCode::PlanningFieldsMissing,
            format!(
                "The prior `{}` is stated at a reference `{field}` scales, and the entry of \
                 `{model}` states no `{field}`, so its figure cannot be scaled to it.",
                row.id
            ),
        )
    };
    let Some(reference_b) = row.reference_params_b.filter(|b| b.is_finite() && *b > 0.0) else {
        return Err(Reason::new(
            ReasonCode::NoSpeedPrior,
            format!(
                "The prior `{}` states no `reference_params_b`, which its coefficient's \
                 definition requires, so the model it was measured on is not known and its figure \
                 cannot be scaled. The nearest row is not borrowed.",
                row.id
            ),
        ));
    };
    if !(at.active_b.is_finite() && at.active_b > 0.0) {
        return Err(Reason::new(
            ReasonCode::PlanningFieldsMissing,
            format!(
                "The entry of `{model}` states no positive `params.active_b`, so the prior `{}` \
                 cannot be scaled to it.",
                row.id
            ),
        ));
    }
    let mut ratios = vec![ScaleRatio {
        of: ScaleOf::ActiveParams,
        plan: at.active_b,
        reference: reference_b,
    }];
    // Counts far below where a float loses a whole number.
    #[allow(clippy::cast_precision_loss)]
    let count = |value: u64| value as f64;
    for (reference, of, planned, field) in [
        (
            row.reference_pixels,
            ScaleOf::Pixels,
            at.pixels,
            "serving.pixels",
        ),
        (
            row.reference_steps,
            ScaleOf::Steps,
            at.steps,
            "serving.steps",
        ),
        (
            row.reference_frames,
            ScaleOf::Frames,
            at.frames,
            "serving.frames",
        ),
    ] {
        let Some(reference) = reference else {
            continue;
        };
        let Some(planned) = planned.filter(|value| *value > 0) else {
            return Err(missing(field));
        };
        if !(reference.is_finite() && reference > 0.0) {
            return Err(missing(field));
        }
        ratios.push(ScaleRatio {
            of,
            plan: count(planned),
            reference,
        });
    }
    let product: f64 = ratios
        .iter()
        .map(|ratio| ratio.plan / ratio.reference)
        .product();
    let by = if higher_is_better {
        1.0 / product
    } else {
        product
    };
    Ok(Scaled {
        range: scaled(row.range(), by),
        row,
        ratios,
    })
}

/// Estimates a slot's own figure for one placement (spec F06, D-F06-66, D-F06-68): the first row
/// of the slot's coefficient that applies to the device holding the weights, in the table's
/// order, times the ratios its references name; for a mixture of experts and a rate, times the
/// first applying `moe_pp_factor` row. Beside `tts_rtf`, the first audio's milliseconds where a
/// row of `tts_ttfa_reference_ms` applies.
///
/// # Errors
///
/// `NO_SPEED_PRIOR` when no row applies, or the model is a mixture of experts and no factor
/// applies; `PLANNING_FIELDS_MISSING`, naming the field, when the entry does not state a figure a
/// ratio compares.
#[allow(clippy::too_many_arguments)]
pub fn estimate_figure(
    metric: TestKind,
    coefficient: PriorCoefficient,
    first_audio: Option<PriorCoefficient>,
    params: ModelParams,
    at: PlannedAt,
    backend: Option<Backend>,
    devices: &[DeviceMemory],
    facts: &dyn Facts,
    priors: &[SpeedPrior],
    model: &str,
) -> Result<(SlotEstimate, Vec<Reason>), Vec<Reason>> {
    let Some(device) = devices.iter().find(|device| device.weights_bytes > 0) else {
        return Err(vec![Reason::new(
            ReasonCode::NoSpeedPrior,
            "The placement holds no weights on any device, so there is nothing to estimate.",
        )]);
    };
    let looking = Looking {
        device,
        backend,
        facts,
        priors,
    };
    let higher = metric.higher_is_better();
    let Some(row) = looking.first(&[coefficient], device.pool) else {
        return Err(vec![Reason::new(
            ReasonCode::NoSpeedPrior,
            format!(
                "No `{}` prior of this release applies to {} (`{}` memory{}), so the `{}` of \
                 `{model}` cannot be estimated. The nearest row is not borrowed.",
                coefficient.as_str(),
                place(&device.device),
                device.pool.as_str(),
                backend.map_or_else(
                    || ", no backend stated for the engine".to_owned(),
                    |backend| format!(", backend `{}`", backend.as_str())
                ),
                metric.as_str()
            ),
        )]);
    };
    let found = scale(row, at, higher, model).map_err(|reason| vec![reason])?;
    let mut figure = found.range;
    let mut notes = row_notes(row, device, "estimate");
    let mut moe_prior = None;
    if params.moe && higher {
        let Some(factor) = looking.first(&[PriorCoefficient::MoePpFactor], device.pool) else {
            return Err(vec![Reason::new(
                ReasonCode::NoSpeedPrior,
                format!(
                    "`{model}` is a mixture of experts, and no prior of this release states what \
                     one achieves of the dense rate in {}.",
                    place(&device.device)
                ),
            )]);
        };
        let by = factor.range();
        figure = Spread {
            low: figure.low * by.low,
            mid: figure.mid * by.mid,
            high: figure.high * by.high,
            stated: figure.stated && by.stated,
        };
        notes.extend(row_notes(factor, device, "estimate"));
        moe_prior = Some(factor.id.clone());
    }
    let first_audio_ms = first_audio
        .and_then(|beside| looking.first(&[beside], device.pool))
        .and_then(|row| {
            let scaled = scale(row, at, false, model).ok()?;
            notes.extend(row_notes(row, device, "first audio"));
            Some(scaled.range)
        })
        .map(|range| SpeedRange {
            low: range.low,
            mid: range.mid,
            high: range.high,
        });
    Ok((
        SlotEstimate {
            level: EvidenceLevel::Prior,
            metric,
            figure: SpeedRange {
                low: figure.low,
                mid: figure.mid,
                high: figure.high,
            },
            first_audio_ms,
            basis: vec![SlotBasis {
                device: device.device.clone(),
                pool: device.pool,
                coefficient,
                prior: found.row.id.clone(),
                prior_rows: found.row.rows,
                basis: found.row.basis,
                spread: found.row.spread,
                ratios: found.ratios,
                moe_prior,
            }],
        },
        notes,
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::budget::budgets;
    use crate::budget::tests::{
        APPLE_LAPTOP, NVIDIA_SERVER, THIS_MACHINE, machine, rules, thresholds,
    };
    use fire_kb::{ChainedFacts, JsonFacts, profile_facts};
    use fire_types::kb::ResultsIndex;
    use fire_types::{MachineProfile, RAM_DEVICE};
    use serde_json::json;

    /// The prior table of a real release, in its own order.
    pub(crate) fn real_priors() -> Vec<SpeedPrior> {
        let index: ResultsIndex = serde_json::from_str(include_str!(
            "../../fire-types/tests/kb/edge-43/index/results.json"
        ))
        .unwrap();
        index.priors
    }

    fn row<'a>(priors: &'a [SpeedPrior], id: &str) -> &'a SpeedPrior {
        priors.iter().find(|prior| prior.id == id).unwrap()
    }

    fn holding(device: &str, pool: MemoryPool, weights_bytes: u64) -> DeviceMemory {
        DeviceMemory {
            device: device.to_owned(),
            pool,
            budget_bytes: 0,
            headroom_bytes: 0,
            weights_bytes,
            kv_bytes: 0,
            state_bytes: 0,
            buffers_bytes: None,
            planned_bytes: weights_bytes,
            spare_bytes: 0,
            working_set_bytes: None,
            fill: None,
            floor: None,
        }
    }

    fn dense() -> ModelParams {
        ModelParams {
            total_b: 8.0,
            active_b: 8.0,
            moe: false,
        }
    }

    fn close(left: f64, right: f64) -> bool {
        (left - right).abs() <= right.abs() * 1e-12
    }

    /// A recorded machine's facts as the estimator reads them: the profile with the best device
    /// bound, and the summary the real class rules derive, with the candidate's facts in front.
    fn estimate_on(
        profile: &MachineProfile,
        plan: &serde_json::Value,
        params: ModelParams,
        backend: Option<Backend>,
        weights_bytes: u64,
    ) -> Result<Estimated, Vec<Reason>> {
        let machine = profile_facts(profile);
        let found = budgets(&rules(), &machine, Some(&thresholds()));
        let best = found.best.clone().unwrap();
        let summary = found.summary.as_facts();
        let bound = machine
            .with_device(found.summary.best_device_id.as_deref().unwrap())
            .unwrap();
        let candidate = JsonFacts::new(json!({ "plan": plan }));
        let facts = ChainedFacts::new(vec![&candidate, &summary, &*bound]);
        let device = holding(&best.device, best.pool, weights_bytes);
        estimate_speed(params, backend, &[device], &facts, &real_priors())
    }

    #[test]
    fn with_no_table_there_is_no_speed_and_no_coefficient() {
        let ram = holding(RAM_DEVICE, MemoryPool::Ram, 4_000_000_000);
        let facts = JsonFacts::new(json!({}));
        let reasons = estimate_speed(dense(), None, &[ram], &facts, &[]).unwrap_err();
        assert_eq!(reasons.len(), 1);
        assert_eq!(reasons[0].code, ReasonCode::NoSpeedPrior);
        assert!(reasons[0].detail.contains("main memory"));
        assert!(reasons[0].detail.contains("not borrowed"));
    }

    /// One measurement of a row: `test` at `depth`, at `tps`.
    fn measured(test: TestKind, depth: Option<u64>, tps: f64) -> RowMeasurement {
        RowMeasurement {
            test,
            tokens: Some(128),
            depth,
            prompt_tokens: None,
            tps: Some(tps),
            std: None,
            ms: None,
            value: None,
            engine_prompt_tokens: None,
            engine_completion_tokens: None,
            prompt_sizing: None,
            in_flight: None,
            queued_ms: None,
            streams: None,
        }
    }

    /// A speed basis of one card holding a dense file of `bytes`, under `prior`.
    fn on_a_card(bytes: u64) -> SpeedEstimate {
        SpeedEstimate {
            level: EvidenceLevel::Prior,
            tg_tps: SpeedRange {
                low: 30.0,
                mid: 40.0,
                high: 50.0,
            },
            depth: 0,
            basis: vec![SpeedBasis {
                device: "gpu:pci:0000:01:00.0".to_owned(),
                pool: MemoryPool::Vram,
                prior: "prior.nvidia-cuda.13g5-to-25g5.achieved".to_owned(),
                prior_rows: 23,
                basis: PriorBasis::Derived,
                spread: None,
                of: None,
                bandwidth_gbps: None,
                bytes_per_token: bytes,
                moe_prior: None,
                pp_prior: Some("prior.nvidia-cuda.13g5-to-25g5.pp".to_owned()),
                pp_reference_params_b: Some(6.74),
                rests_on: Vec::new(),
                overhead: None,
            }],
        }
    }

    // ── the size term and what a prior rests on (D-F06-92, D-F06-93) ───────────────────────

    /// A card's bandwidth row, from open community measurements, and the fixed-cost row the
    /// knowledge base's D-K14-15 proposes. Nobody here measured either: they are arithmetic.
    fn sized_table(max_share: f64) -> Vec<SpeedPrior> {
        serde_json::from_value(json!([
            { "id": "prior.card.achieved", "coefficient": "achieved_gbps", "pool": "vram",
              "value": 400.0, "low": 300.0, "high": 500.0, "spread": "p10-p90", "rows": 12,
              "basis": "derived", "derived": "2026-11-19",
              "source_refs": [{ "kind": "open-community-data", "ref": "prior.card.achieved", "read": "2026-11-19" }] },
            { "id": "prior.ram.achieved", "coefficient": "achieved_gbps", "pool": "ram",
              "value": 40.0, "low": 30.0, "high": 50.0, "spread": "range", "rows": 3,
              "basis": "derived", "derived": "2026-11-19",
              "sources": [{ "url": "https://example.com/measured", "read": "2026-11-19" }] },
            { "id": "prior.moe.factor", "coefficient": "moe_factor",
              "value": 0.78, "low": 0.7, "high": 0.85, "spread": "range", "rows": 2,
              "basis": "derived", "derived": "2026-11-19",
              "source_refs": [{ "kind": "open-community-data", "ref": "prior.moe.factor", "read": "2026-11-19" }] },
            { "id": "prior.token-overhead", "coefficient": "token_overhead_ms",
              "reference_gb": 3.82, "max_share": max_share,
              "value": 2.2, "low": 0.45, "high": 4.3, "spread": "range", "rows": 7,
              "basis": "derived", "derived": "2026-11-19",
              "source_refs": [{ "kind": "open-community-data", "ref": "prior.token-overhead", "read": "2026-11-19" }] }
        ]))
        .unwrap()
    }

    /// The bandwidth row alone: the same table less its fixed-cost row.
    fn without_overhead(table: &[SpeedPrior]) -> Vec<SpeedPrior> {
        table
            .iter()
            .filter(|prior| prior.coefficient != PriorCoefficient::TokenOverheadMs)
            .cloned()
            .collect()
    }

    fn card(bytes: u64) -> DeviceMemory {
        holding("gpu:pci:0000:01:00.0", MemoryPool::Vram, bytes)
    }

    fn on_card(bytes: u64, table: &[SpeedPrior]) -> Estimated {
        estimate_speed(
            dense(),
            None,
            &[card(bytes)],
            &JsonFacts::new(json!({})),
            table,
        )
        .unwrap()
    }

    /// The time of a token by D-F06-92's formula, in seconds: `A / B + c × (1 − A / A_ref)`
    /// with `c` the smaller of the row's milliseconds and `max_share × A_ref / B`.
    fn formula(bytes: f64, gbps: f64, ms: f64, max_share: f64) -> f64 {
        let rate = gbps * 1e9;
        let reference = 3.82e9;
        let cost = (ms / 1e3).min(max_share * reference / rate);
        bytes / rate + cost * (1.0 - bytes / reference)
    }

    /// A-F06-54: at the reference size the estimate is unchanged to the last digit.
    #[test]
    fn a54_at_the_reference_size_the_estimate_is_what_the_bandwidth_gives() {
        let table = sized_table(0.3);
        let (sized, notes) = on_card(3_820_000_000, &table);
        let (plain, _) = on_card(3_820_000_000, &without_overhead(&table));
        assert_eq!(sized.tg_tps, plain.tg_tps, "to the last digit");
        assert!(
            notes
                .iter()
                .all(|note| note.code != ReasonCode::OverheadRowUnusable)
        );
        let overhead = sized.basis[0].overhead.as_ref().unwrap();
        assert_eq!(overhead.prior, "prior.token-overhead");
        assert!(close(overhead.ms, 2.2), "{}", overhead.ms);
        assert!(!overhead.capped);
        assert!(close(overhead.reference_gb, 3.82));
    }

    /// A-F06-54: a file of half the size is slower than its bytes alone, one of twice the size
    /// faster, each by the stated arithmetic, and the range is the widest the row's ends allow.
    #[test]
    fn a54_a_smaller_file_pays_more_than_its_bytes_and_a_larger_one_less() {
        let table = sized_table(0.3);
        for bytes in [1_910_000_000_u64, 7_640_000_000] {
            let (sized, _) = on_card(bytes, &table);
            let (plain, _) = on_card(bytes, &without_overhead(&table));
            #[allow(clippy::cast_precision_loss)]
            let a = bytes as f64;
            assert!(close(sized.tg_tps.mid, 1.0 / formula(a, 400.0, 2.2, 0.3)));
            // The slow end: the larger time of the row's two ends at the low bandwidth.
            let slow = formula(a, 300.0, 0.45, 0.3).max(formula(a, 300.0, 4.3, 0.3));
            assert!(close(sized.tg_tps.low, 1.0 / slow));
            // The fast end: the smaller at the high bandwidth.
            let fast = formula(a, 500.0, 0.45, 0.3).min(formula(a, 500.0, 4.3, 0.3));
            assert!(close(sized.tg_tps.high, 1.0 / fast));
            if bytes < 3_820_000_000 {
                assert!(
                    sized.tg_tps.mid < plain.tg_tps.mid,
                    "slower than its bytes alone"
                );
            } else {
                assert!(
                    sized.tg_tps.mid > plain.tg_tps.mid,
                    "faster than its bytes alone"
                );
            }
            assert!(sized.tg_tps.low <= sized.tg_tps.mid && sized.tg_tps.mid <= sized.tg_tps.high);
        }
    }

    /// A-F06-54: on a fast card the cap decides `c`; the time stays above nought at any size.
    #[test]
    fn a54_on_a_fast_card_the_cap_decides_the_fixed_cost() {
        // A tenth of a share: 0.1 × 3.82 GB / 400 GB/s is 0.955 ms, under the row's 2.2.
        let table = sized_table(0.1);
        let (sized, _) = on_card(1_000_000_000, &table);
        let overhead = sized.basis[0].overhead.as_ref().unwrap();
        assert!(overhead.capped);
        assert!(
            close(overhead.ms, 0.1 * 3.82e9 / 400e9 * 1e3),
            "{}",
            overhead.ms
        );
        assert!(close(sized.tg_tps.mid, 1.0 / formula(1e9, 400.0, 2.2, 0.1)));
        // A file a hundred times the reference: still a positive time, and a figure.
        let (huge, _) = on_card(382_000_000_000, &table);
        assert!(huge.tg_tps.low > 0.0 && huge.tg_tps.high.is_finite());
    }

    /// A-F06-54: with no row, with a split plan and with an unusable row the estimate is today's.
    #[test]
    fn a54_no_row_a_split_and_an_unusable_row_leave_the_estimate_as_it_was() {
        let table = sized_table(0.3);
        let plain = without_overhead(&table);
        let bytes = 2_000_000_000;
        // No row.
        let (none, _) = on_card(bytes, &plain);
        assert_eq!(none.basis[0].overhead, None);
        // A split: weights on the card and in main memory.
        let split = [card(bytes), holding(RAM_DEVICE, MemoryPool::Ram, bytes)];
        let facts = JsonFacts::new(json!({}));
        let (with, _) = estimate_speed(dense(), None, &split, &facts, &table).unwrap();
        let (without, _) = estimate_speed(dense(), None, &split, &facts, &plain).unwrap();
        assert_eq!(with.tg_tps, without.tg_tps);
        assert!(with.basis.iter().all(|basis| basis.overhead.is_none()));
        // A row whose share is not below one, or not above nought: not laid on, and said.
        for share in [1.0, 0.0, -0.2] {
            let (unusable, notes) = on_card(bytes, &sized_table(share));
            assert_eq!(unusable.tg_tps, none.tg_tps, "{share}");
            assert_eq!(unusable.basis[0].overhead, None);
            let said = notes
                .iter()
                .find(|note| note.code == ReasonCode::OverheadRowUnusable)
                .unwrap_or_else(|| panic!("{share}: no note"));
            assert!(
                said.detail.contains("`prior.token-overhead`"),
                "{}",
                said.detail
            );
        }
    }

    /// A-F06-55's first half (D-F06-93): the basis carries each row's kind with its rows, and no
    /// address anywhere in what is written.
    #[test]
    fn a55_a_basis_says_what_its_rows_rest_on_and_never_where() {
        let table = sized_table(0.3);
        let moe = ModelParams {
            total_b: 30.0,
            active_b: 3.0,
            moe: true,
        };
        let (found, _) = estimate_speed(
            moe,
            None,
            &[card(16_000_000_000)],
            &JsonFacts::new(json!({})),
            &table,
        )
        .unwrap();
        let basis = &found.basis[0];
        let named: Vec<(&str, &str, u64)> = basis
            .rests_on
            .iter()
            .map(|source| (source.prior.as_str(), source.kind.as_str(), source.rows))
            .collect();
        assert_eq!(
            named,
            [
                ("prior.card.achieved", "open-community-data", 12),
                ("prior.moe.factor", "open-community-data", 2),
                ("prior.token-overhead", "open-community-data", 7),
            ]
        );
        let written = serde_json::to_string(&found).unwrap();
        assert!(!written.contains("://"), "no address: {written}");

        // A row with an ordinary source and no neutral reference rests on nothing it names.
        let (ram, _) = estimate_speed(
            dense(),
            None,
            &[holding(RAM_DEVICE, MemoryPool::Ram, 4_000_000_000)],
            &JsonFacts::new(json!({})),
            &without_overhead(&table),
        )
        .unwrap();
        assert_eq!(ram.basis[0].rests_on.len(), 0);
        let written = serde_json::to_string(&ram).unwrap();
        assert!(!written.contains("example.com"), "{written}");
    }

    /// A-F18-19 (spec F18, D-F18-45; F06, D-F06-91): the division run backwards over a card.
    #[test]
    fn a19_a_card_states_its_achieved_bandwidth_and_prompt_speed_with_their_rows() {
        let rows = [
            measured(TestKind::Pp, Some(0), 2_000.0),
            measured(TestKind::Tg, Some(4_096), 30.0),
            measured(TestKind::Tg, Some(0), 41.0),
        ];
        let found = coefficients(&rows, &on_a_card(5_000_000_000), dense()).unwrap();
        assert_eq!(found.estimator_version, ESTIMATOR_VERSION);
        assert_eq!(found.pool, MemoryPool::Vram);
        // 41 tokens a second, 5 GB a token: 205 GB/s — the depth-0 measurement, not the deeper.
        assert!(close(found.achieved_gbps.unwrap(), 205.0));
        assert_eq!(found.bandwidth_fraction, None);
        // 2000 tokens a second of an 8-billion model is 2373.9 of a 6.74-billion one.
        assert!(close(found.pp_reference_tps.unwrap(), 2_000.0 * 8.0 / 6.74));
        assert_eq!(
            found.priors.achieved_gbps.as_deref(),
            Some("prior.nvidia-cuda.13g5-to-25g5.achieved")
        );
        assert_eq!(
            found.priors.pp_reference_tps.as_deref(),
            Some("prior.nvidia-cuda.13g5-to-25g5.pp")
        );
        // The row it goes into names its own fields only.
        let written = serde_json::to_value(&found).unwrap();
        assert!(written["priors"].get("bandwidth_fraction").is_none());
    }

    /// A-F18-19: what is not stated, and why.
    #[test]
    fn a19_a_split_a_mixture_of_experts_and_a_missing_measurement_state_what_they_can() {
        let both = [
            measured(TestKind::Pp, None, 900.0),
            measured(TestKind::Tg, None, 20.0),
        ];
        // Two devices: one bandwidth cannot be read back from a sum.
        let mut split = on_a_card(4_000_000_000);
        let mut other = split.basis[0].clone();
        other.device = RAM_DEVICE.to_owned();
        other.pool = MemoryPool::Ram;
        split.basis.push(other);
        assert_eq!(coefficients(&both, &split, dense()), None);
        // A mixture of experts: its factor and its bandwidth are one product.
        let moe = ModelParams {
            total_b: 30.0,
            active_b: 3.0,
            moe: true,
        };
        assert_eq!(coefficients(&both, &on_a_card(4_000_000_000), moe), None);
        // No generation at no depth: the prompt speed alone.
        let prompt_only = [
            measured(TestKind::Pp, Some(0), 900.0),
            measured(TestKind::Tg, Some(4_096), 20.0),
        ];
        let found = coefficients(&prompt_only, &on_a_card(4_000_000_000), dense()).unwrap();
        assert_eq!(found.achieved_gbps, None);
        assert_eq!(found.priors.achieved_gbps, None);
        assert!(found.pp_reference_tps.is_some());
        // No prompt row applied: the prompt speed is not stated, and nothing at all is a `None`.
        let mut no_pp = on_a_card(4_000_000_000);
        no_pp.basis[0].pp_prior = None;
        no_pp.basis[0].pp_reference_params_b = None;
        assert_eq!(coefficients(&prompt_only, &no_pp, dense()), None);
    }

    #[test]
    fn this_machine_rests_on_the_proposal_for_a_processor_and_says_so() {
        // The recorded profile is a fast probe, so it carries no measured bandwidth; a full probe
        // adds one. The figure here stands for that measurement.
        let mut profile = machine(THIS_MACHINE);
        let weights = 4_000_000_000_u64;
        let plan = json!({ "size_class": "small", "slot": "text" });

        // As recorded: the row applies, and what it is a fraction of is not there.
        let reasons =
            estimate_on(&profile, &plan, dense(), Some(Backend::Cpu), weights).unwrap_err();
        assert_eq!(reasons.len(), 1);
        assert_eq!(reasons[0].code, ReasonCode::BandwidthUnknown);
        assert!(reasons[0].detail.contains("memory.measured_bandwidth_gbps"));
        assert!(reasons[0].detail.contains("full probe"));

        profile.memory.measured_bandwidth_gbps = Some(20.0);
        let (estimate, notes) =
            estimate_on(&profile, &plan, dense(), Some(Backend::Cpu), weights).unwrap();
        let priors = real_priors();
        let proposal = row(&priors, "prior.ram-cpu.fraction");
        // The published fraction of the measured bandwidth, over the bytes a token reads.
        let expected = proposal.value * 20.0 * BYTES_PER_GB / 4_000_000_000.0;
        assert!(close(estimate.tg_tps.mid, expected));
        assert!(close(estimate.tg_tps.low, expected) && close(estimate.tg_tps.high, expected));
        assert_eq!(estimate.level, EvidenceLevel::Prior);
        assert_eq!(estimate.depth, 0);

        // The evidence travels with the estimate: which row, how many rows, and that it is a
        // proposal.
        let basis = &estimate.basis[0];
        assert_eq!(basis.device, RAM_DEVICE);
        assert_eq!(basis.prior, "prior.ram-cpu.fraction");
        assert_eq!(basis.prior_rows, 0);
        assert_eq!(basis.basis, PriorBasis::Proposal);
        assert_eq!(basis.spread, None);
        assert_eq!(basis.of.as_deref(), Some("memory.measured_bandwidth_gbps"));
        assert_eq!(basis.bandwidth_gbps, Some(20.0));
        assert_eq!(basis.bytes_per_token, weights);

        // A-F18-19: measured here at 4 tokens a second, the row states 16 GB/s, which is 0.8 of
        // the measured 20, under the fraction row that applied; the figure itself names no row,
        // because the row that applied is a fraction.
        let rows = [measured(TestKind::Tg, Some(0), 4.0)];
        let found = coefficients(&rows, &estimate, dense()).unwrap();
        assert_eq!(found.pool, MemoryPool::Ram);
        assert!(close(found.achieved_gbps.unwrap(), 16.0));
        assert!(close(found.bandwidth_fraction.unwrap(), 0.8));
        assert_eq!(
            found.priors.bandwidth_fraction.as_deref(),
            Some("prior.ram-cpu.fraction")
        );
        assert_eq!(found.priors.achieved_gbps, None);
        let codes: Vec<ReasonCode> = notes.iter().map(|note| note.code).collect();
        assert_eq!(
            codes,
            [ReasonCode::PriorIsAProposal, ReasonCode::SpreadNotStated]
        );
        assert!(notes[0].detail.contains("0 measured rows"));

        // The same row applies whatever backend the engine would use, or none: it names none.
        let (without, _) = estimate_on(&profile, &plan, dense(), None, weights).unwrap();
        assert_eq!(without.basis[0].prior, "prior.ram-cpu.fraction");
    }

    #[test]
    fn a_card_takes_the_row_for_its_vendor_its_size_and_its_backend() {
        let profile = machine(NVIDIA_SERVER);
        let weights = 10_000_000_000_u64;
        let plan = json!({ "size_class": "small", "slot": "text" });
        let (estimate, notes) =
            estimate_on(&profile, &plan, dense(), Some(Backend::Cuda13), weights).unwrap();

        // The row is the one whose condition holds for this card: found here by evaluating the
        // table, not by naming it.
        let priors = real_priors();
        let basis = &estimate.basis[0];
        let used = row(&priors, &basis.prior);
        assert_eq!(used.coefficient, PriorCoefficient::AchievedGbps);
        assert_eq!(used.pool, Some(MemoryPool::Vram));
        assert!(used.backends.contains(&Backend::Cuda13));
        assert_eq!(basis.basis, PriorBasis::Derived);
        assert_eq!(basis.prior_rows, used.rows);
        assert!(basis.prior_rows > 0);
        assert_eq!(basis.spread, used.spread);
        assert_eq!(basis.of, None);
        assert_eq!(basis.bandwidth_gbps, None);

        // The range is the row's own, divided by the bytes a token reads.
        let per_token = 10_000_000_000.0;
        assert!(close(
            estimate.tg_tps.low,
            used.low.unwrap() * BYTES_PER_GB / per_token
        ));
        assert!(close(
            estimate.tg_tps.mid,
            used.value * BYTES_PER_GB / per_token
        ));
        assert!(close(
            estimate.tg_tps.high,
            used.high.unwrap() * BYTES_PER_GB / per_token
        ));
        assert!(estimate.tg_tps.low < estimate.tg_tps.mid);
        assert!(estimate.tg_tps.mid < estimate.tg_tps.high);
        assert_eq!(notes, [], "a derived row with a range needs no caveat");
    }

    #[test]
    fn a_backend_the_row_does_not_name_has_no_prior_and_none_is_borrowed() {
        let profile = machine(NVIDIA_SERVER);
        let plan = json!({ "size_class": "small", "slot": "text" });
        for backend in [Some(Backend::Vulkan), None] {
            let reasons =
                estimate_on(&profile, &plan, dense(), backend, 10_000_000_000).unwrap_err();
            assert_eq!(reasons.len(), 1);
            assert_eq!(reasons[0].code, ReasonCode::NoSpeedPrior, "{backend:?}");
        }
        let unstated = estimate_on(&profile, &plan, dense(), None, 10_000_000_000).unwrap_err();
        assert!(unstated[0].detail.contains("no backend stated"));
    }

    #[test]
    fn unified_memory_is_a_fraction_of_a_fact_this_recorded_profile_does_not_carry() {
        // The table has a row for unified memory, as a fraction of the rated bandwidth. The
        // recorded machine did not report a rated bandwidth, so the row applies and cannot be
        // used — which is said, and is not the same as there being no row.
        let profile = machine(APPLE_LAPTOP);
        let plan = json!({ "size_class": "small", "slot": "text" });
        let reasons = estimate_on(
            &profile,
            &plan,
            dense(),
            Some(Backend::Metal),
            10_000_000_000,
        )
        .unwrap_err();
        assert_eq!(reasons[0].code, ReasonCode::BandwidthUnknown);
        assert!(
            reasons[0]
                .detail
                .contains("memory.theoretical_bandwidth_gbps")
        );

        // With the fact, the estimate is the row's fraction of it.
        let mut reported = profile.clone();
        reported.memory.theoretical_bandwidth_gbps = Some(100.0);
        let (estimate, notes) = estimate_on(
            &reported,
            &plan,
            dense(),
            Some(Backend::Metal),
            10_000_000_000,
        )
        .unwrap();
        let priors = real_priors();
        let used = row(&priors, &estimate.basis[0].prior);
        assert_eq!(used.pool, Some(MemoryPool::Unified));
        assert_eq!(estimate.basis[0].pool, MemoryPool::Unified);
        assert!(close(
            estimate.tg_tps.mid,
            used.value * 100.0 * BYTES_PER_GB / 1e10
        ));
        assert_eq!(estimate.basis[0].bandwidth_gbps, Some(100.0));
        assert_eq!(notes, []);
    }

    #[test]
    fn a_mixture_of_experts_reads_its_active_share_and_takes_the_published_factor() {
        let mut profile = machine(THIS_MACHINE);
        profile.memory.measured_bandwidth_gbps = Some(20.0);
        let weights = 8_000_000_000_u64;
        let experts = ModelParams {
            total_b: 40.0,
            active_b: 10.0,
            moe: true,
        };
        let priors = real_priors();
        let fraction = row(&priors, "prior.ram-cpu.fraction").value;

        // The factor's own condition reads the candidate's size class.
        let as_experts = json!({ "size_class": "moe", "slot": "text" });
        let (estimate, _) =
            estimate_on(&profile, &as_experts, experts, Some(Backend::Cpu), weights).unwrap();
        let basis = &estimate.basis[0];
        let factor = row(&priors, basis.moe_prior.as_deref().unwrap());
        assert_eq!(factor.coefficient, PriorCoefficient::MoeFactor);
        // A quarter of the file per token, at the fraction of the measured bandwidth times the
        // factor.
        assert_eq!(basis.bytes_per_token, weights / 4);
        let per_token = 2_000_000_000.0;
        let dense_bandwidth = fraction * 20.0 * BYTES_PER_GB;
        assert!(close(
            estimate.tg_tps.mid,
            dense_bandwidth * factor.value / per_token
        ));
        assert!(close(
            estimate.tg_tps.low,
            dense_bandwidth * factor.low.unwrap() / per_token
        ));
        assert!(close(
            estimate.tg_tps.high,
            dense_bandwidth * factor.high.unwrap() / per_token
        ));

        // A mixture of experts whose candidate the factor's condition does not hold for has no
        // factor, and then no speed: an estimate without it would be knowingly too fast.
        let as_dense = json!({ "size_class": "small", "slot": "text" });
        let reasons =
            estimate_on(&profile, &as_dense, experts, Some(Backend::Cpu), weights).unwrap_err();
        assert_eq!(reasons[0].code, ReasonCode::NoSpeedPrior);
        assert!(reasons[0].detail.contains("mixture of experts"));
    }

    #[test]
    fn a_split_adds_the_time_of_each_side_and_names_the_row_of_each() {
        let mut profile = machine(NVIDIA_SERVER);
        profile.memory.measured_bandwidth_gbps = Some(40.0);
        let machine_facts = profile_facts(&profile);
        let found = budgets(&rules(), &machine_facts, Some(&thresholds()));
        let card = found.best.clone().unwrap();
        let summary = found.summary.as_facts();
        let bound = machine_facts.with_device(&card.device).unwrap();
        let candidate = JsonFacts::new(json!({ "plan": { "size_class": "small" } }));
        let facts = ChainedFacts::new(vec![&candidate, &summary, &*bound]);

        let devices = [
            holding(&card.device, MemoryPool::Vram, 6_000_000_000),
            holding(RAM_DEVICE, MemoryPool::Ram, 2_000_000_000),
        ];
        let priors = real_priors();
        let (estimate, notes) =
            estimate_speed(dense(), Some(Backend::Cuda12), &devices, &facts, &priors).unwrap();
        assert_eq!(estimate.basis.len(), 2);
        let on_card = row(&priors, &estimate.basis[0].prior);
        let in_ram = row(&priors, &estimate.basis[1].prior);
        assert_eq!(on_card.pool, Some(MemoryPool::Vram));
        assert_eq!(in_ram.pool, Some(MemoryPool::Ram));

        let seconds =
            6e9 / (on_card.value * BYTES_PER_GB) + 2e9 / (in_ram.value * 40.0 * BYTES_PER_GB);
        assert!(close(estimate.tg_tps.mid, 1.0 / seconds));
        // The part in main memory is the slow part, although it is the smaller one.
        assert!(2e9 / (in_ram.value * 40.0 * BYTES_PER_GB) > 6e9 / (on_card.value * BYTES_PER_GB));
        // And it rests on the proposal, which the estimate says.
        assert!(
            notes
                .iter()
                .any(|note| note.code == ReasonCode::PriorIsAProposal)
        );
    }

    #[test]
    fn the_first_row_that_applies_is_the_prior_because_the_order_is_the_rule() {
        // Two rows that both apply: the table's order decides, not the size of the figure.
        let ram = holding(RAM_DEVICE, MemoryPool::Ram, 1_000_000_000);
        let facts = JsonFacts::new(json!({}));
        let mut first = real_priors()
            .into_iter()
            .find(|prior| prior.coefficient == PriorCoefficient::AchievedGbps)
            .unwrap();
        first.when = None;
        first.backends.clear();
        first.pool = Some(MemoryPool::Ram);
        let mut second = first.clone();
        second.id = format!("{}.second", first.id);
        second.value *= 2.0;
        second.low = second.low.map(|low| low * 2.0);
        second.high = second.high.map(|high| high * 2.0);

        let in_order = [first.clone(), second.clone()];
        let (estimate, _) =
            estimate_speed(dense(), None, std::slice::from_ref(&ram), &facts, &in_order).unwrap();
        assert_eq!(estimate.basis[0].prior, first.id);

        let reversed = [second.clone(), first];
        let (estimate, _) = estimate_speed(dense(), None, &[ram], &facts, &reversed).unwrap();
        assert_eq!(estimate.basis[0].prior, second.id);
    }

    #[test]
    fn a_row_about_another_pool_is_not_this_devices_prior() {
        let profile = machine(NVIDIA_SERVER);
        let machine_facts = profile_facts(&profile);
        let found = budgets(&rules(), &machine_facts, Some(&thresholds()));
        let summary = found.summary.as_facts();
        let bound = machine_facts
            .with_device(found.summary.best_device_id.as_deref().unwrap())
            .unwrap();
        let facts = ChainedFacts::new(vec![&summary, &*bound]);
        // Only the rows for a card's own memory, asked about main memory: none applies.
        let cards_only: Vec<SpeedPrior> = real_priors()
            .into_iter()
            .filter(|prior| prior.pool == Some(MemoryPool::Vram))
            .collect();
        let ram = holding(RAM_DEVICE, MemoryPool::Ram, 1_000_000_000);
        let reasons = estimate_speed(dense(), Some(Backend::Cuda13), &[ram], &facts, &cards_only)
            .unwrap_err();
        assert_eq!(reasons[0].code, ReasonCode::NoSpeedPrior);
    }
}
