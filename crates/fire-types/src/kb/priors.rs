// SPDX-License-Identifier: Apache-2.0
//! One row of the estimator's prior table: `priors[]` of `index/results.json` (spec F06, D-F06-14).
//!
//! `ever-co/fire-kb/schema/1/result-priors.schema.json#/$defs/prior` is the contract, and this
//! type follows it field for field. The table is `results/priors.yaml` in the knowledge base,
//! compiled into the index **unchanged and in the file's order** — the order is the rule: for one
//! coefficient the first row that applies is the prior.
//!
//! A row applies when the candidate's backend is among its `backends`, its `pool` is the pool
//! asked about, and its `when` holds; a field a row leaves out does not restrict. When no row
//! applies there is no prior, and that is an answer: the estimator says so with a code and never
//! borrows the nearest row.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::kb::article::SourceRef;
use crate::kb::predicate::{FactPath, Predicate};
use crate::kb::time::KbDate;

/// One pooled coefficient for one group of machines, with the evidence it rests on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeedPrior {
    /// `prior.<slug>`. An estimate names the row it rests on by this.
    pub id: String,
    /// Which coefficient the row states.
    pub coefficient: PriorCoefficient,
    /// The memory pool a bandwidth coefficient describes. The schema requires it of
    /// `achieved_gbps` and `bandwidth_fraction`; a row without one is about no pool in particular.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<MemoryPool>,
    /// The backends the row was measured on. Empty: the row does not restrict by backend.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backends: Vec<Backend>,
    /// When the row applies: a predicate over the machine's facts, the derived summary and the
    /// candidate (`plan.*`, spec F06 §5). Absent: always.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<Predicate>,
    /// For `bandwidth_fraction`: the numeric fact, in gigabytes per second, the fraction is of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<FactPath>,
    /// The pooled value.
    pub value: f64,
    /// The low end of the rows it was pooled from. A `derived` row has one; a `proposal` has not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low: Option<f64>,
    /// The high end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high: Option<f64>,
    /// What `low` and `high` are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spread: Option<SpreadKind>,
    /// How many measured rows the value was pooled from; 0 for a proposal with none.
    pub rows: u64,
    /// What the value rests on.
    pub basis: PriorBasis,
    /// For `pp_reference_tps` and the five coefficients of the other slots: the size, in
    /// billions of active parameters, of the model it was measured on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_params_b: Option<f64>,
    /// For `img_s_reference` and `vid_s_reference`: the pixels of one image or frame it was
    /// measured at (spec F06, D-F06-68; the knowledge base's D-K07-23).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_pixels: Option<f64>,
    /// For `img_s_reference` and `vid_s_reference`: the sampling steps it was measured at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_steps: Option<f64>,
    /// For `vid_s_reference`: the frames of the clip it was measured at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_frames: Option<f64>,
    /// For `token_overhead_ms`: the bytes one token reads, in gigabytes (10⁹ bytes), at which the
    /// bandwidth rows were derived and the correction is nought (spec F06, D-F06-92; the knowledge
    /// base's D-K14-15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_gb: Option<f64>,
    /// For `token_overhead_ms`: the largest share of the reference file's own token time the
    /// fixed cost may be. A row whose share is not above nought and below one is not applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_share: Option<f64>,
    /// Where the rows came from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceRef>,
    /// What the row rests on, without an address (spec F03, D-F03-48; the knowledge base's
    /// D-K14-9): written by the knowledge base's compiler in place of a source a release may not
    /// name. Empty on most rows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_refs: Vec<NeutralSource>,
    /// When the value was derived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived: Option<KbDate>,
    /// What a reader must know about the row; a proposal says here that it is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Fields a newer knowledge base of the same major added. Kept, never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl SpeedPrior {
    /// The value with its range: the low end, the value and the high end.
    ///
    /// A row with no `low` or `high` gives its value at that end and says so in
    /// [`Spread::stated`]: the range is then no measure of confidence, and an estimate that uses
    /// it must say so.
    pub fn range(&self) -> Spread {
        Spread {
            low: self.low.unwrap_or(self.value),
            mid: self.value,
            high: self.high.unwrap_or(self.value),
            stated: self.low.is_some() && self.high.is_some(),
        }
    }

    /// Whether the row names this backend, or names none and so does not restrict by backend.
    ///
    /// A candidate with no stated backend matches only a row that names none: a row measured on
    /// particular backends is never applied to a candidate that might run on another.
    pub fn takes_backend(&self, backend: Option<Backend>) -> bool {
        self.backends.is_empty() || backend.is_some_and(|found| self.backends.contains(&found))
    }

    /// Whether the row is about this pool, or about no pool in particular.
    pub fn takes_pool(&self, pool: MemoryPool) -> bool {
        self.pool.is_none_or(|own| own == pool)
    }

    /// The kinds of data the row rests on, each once, in the order the row names them (spec
    /// F06, D-F06-93). Never an address: a neutral reference carries none.
    pub fn source_kinds(&self) -> Vec<&str> {
        let mut kinds: Vec<&str> = Vec::new();
        for source in &self.source_refs {
            if !kinds.contains(&source.kind.as_str()) {
                kinds.push(source.kind.as_str());
            }
        }
        kinds
    }
}

/// A source of a prior named without its address (spec F03, D-F03-48; the knowledge base's
/// D-K14-9): what kind of data it is, the row whose citation stands in the knowledge base's
/// repository, and the day it was read.
///
/// No address is ever made from one: not in a plan, a page, the terminal or a log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NeutralSource {
    /// What the data is, in one word. Read as a word and not as a closed list: the one word
    /// known today is [`NeutralSource::OPEN_COMMUNITY_DATA`], and a word a later release adds is
    /// kept and given no phrase, never refused, so that a prior table never becomes unreadable
    /// for a citation.
    pub kind: String,
    /// The id of the row whose full citation stands in the knowledge base's repository.
    #[serde(rename = "ref")]
    pub row: String,
    /// The day the source was read.
    pub read: KbDate,
}

impl NeutralSource {
    /// Measurements people shared in the open, under a permissive licence: the one kind a
    /// release names today.
    pub const OPEN_COMMUNITY_DATA: &'static str = "open-community-data";
}

/// Which coefficient a prior row states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PriorCoefficient {
    /// Bytes read per second during generation, in gigabytes per second.
    AchievedGbps,
    /// The same, as a fraction of the numeric fact the row names in `of`.
    BandwidthFraction,
    /// A multiplier on achieved bandwidth for a mixture of experts whose bytes per token are
    /// taken as the file times active over total parameters.
    MoeFactor,
    /// Prompt-processing tokens per second, at no depth, of a dense model of
    /// `reference_params_b` billion parameters. Not read in this milestone.
    PpReferenceTps,
    /// The fractional increase in prompt-processing time per token, per token of depth. Not read
    /// in this milestone.
    PpDepthSlope,
    /// A multiplier on prompt-processing speed for a mixture of experts. Not read in this
    /// milestone.
    MoePpFactor,
    /// Seconds of work per second of audio transcribed, for a model of `reference_params_b`
    /// (spec F06, D-F06-68).
    AsrRtfReference,
    /// Seconds of work per second of audio produced, for a model of `reference_params_b`.
    TtsRtfReference,
    /// Milliseconds to the first audio of an answer, for a model of `reference_params_b`.
    TtsTtfaReferenceMs,
    /// Seconds per image, for a model of `reference_params_b` at `reference_pixels` and
    /// `reference_steps`.
    ImgSReference,
    /// Seconds per clip, for a model of `reference_params_b` at `reference_pixels`,
    /// `reference_steps` and `reference_frames`.
    VidSReference,
    /// The fixed cost of a token, in milliseconds, as a correction around the file size the
    /// bandwidth rows were derived at (`reference_gb`), capped by `max_share` (spec F06,
    /// D-F06-92; the knowledge base's D-K14-15).
    TokenOverheadMs,
}

impl PriorCoefficient {
    /// The coefficient as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AchievedGbps => "achieved_gbps",
            Self::BandwidthFraction => "bandwidth_fraction",
            Self::MoeFactor => "moe_factor",
            Self::PpReferenceTps => "pp_reference_tps",
            Self::PpDepthSlope => "pp_depth_slope",
            Self::MoePpFactor => "moe_pp_factor",
            Self::AsrRtfReference => "asr_rtf_reference",
            Self::TtsRtfReference => "tts_rtf_reference",
            Self::TtsTtfaReferenceMs => "tts_ttfa_reference_ms",
            Self::ImgSReference => "img_s_reference",
            Self::VidSReference => "vid_s_reference",
            Self::TokenOverheadMs => "token_overhead_ms",
        }
    }
}

/// The memory a model's weights are held in and read from.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum MemoryPool {
    /// A card's own memory.
    Vram,
    /// Memory shared by the processor and the graphics processor, read by the graphics processor.
    Unified,
    /// System memory read by the processor.
    Ram,
}

impl MemoryPool {
    /// The pool as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Vram => "vram",
            Self::Unified => "unified",
            Self::Ram => "ram",
        }
    }
}

/// What a prior's value rests on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PriorBasis {
    /// The knowledge base's arithmetic over rows published by others.
    Derived,
    /// No measurement stands behind it.
    Proposal,
    /// The median of rows measured by this project and shared by people (spec F18, D-F18-20,
    /// `AR-F06-42`): read here before the knowledge base writes it.
    Measured,
}

impl PriorBasis {
    /// The basis as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Derived => "derived",
            Self::Proposal => "proposal",
            Self::Measured => "measured",
        }
    }
}

/// What a prior's `low` and `high` are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum SpreadKind {
    /// The tenth and the ninetieth percentile of the rows.
    #[serde(rename = "p10-p90")]
    P10P90,
    /// Their smallest and largest value, where the rows are too few for percentiles.
    #[serde(rename = "range")]
    Range,
}

/// A way of running a model on a device, as the knowledge base names them.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum Backend {
    /// The processor.
    Cpu,
    /// One vendor's compute toolkit, major 12.
    Cuda12,
    /// The same toolkit, major 13.
    Cuda13,
    /// That toolkit as one engine bundles it.
    OllamaCuda,
    /// Another vendor's compute stack.
    Rocm,
    /// The cross-vendor graphics and compute interface.
    Vulkan,
    /// A cross-vendor compute language.
    Sycl,
    /// One vendor's graphics and compute interface for its own machines.
    Metal,
    /// The compute layer of one operating system's graphics interface.
    Directml,
    /// One vendor's inference toolkit.
    Openvino,
}

impl Backend {
    /// The backend as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Cuda12 => "cuda12",
            Self::Cuda13 => "cuda13",
            Self::OllamaCuda => "ollama-cuda",
            Self::Rocm => "rocm",
            Self::Vulkan => "vulkan",
            Self::Sycl => "sycl",
            Self::Metal => "metal",
            Self::Directml => "directml",
            Self::Openvino => "openvino",
        }
    }
}

/// A value with its range.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Spread {
    /// The low end, or the value where the row states none.
    pub low: f64,
    /// The value itself, which is what a single number would be.
    pub mid: f64,
    /// The high end, or the value where the row states none.
    pub high: f64,
    /// Whether the row stated both ends. When it did not, the two ends are the value itself and
    /// the range says nothing about confidence.
    pub stated: bool,
}

impl Spread {
    /// Whether the three values are finite, positive and in order: what a rate or a factor must
    /// be before anything is divided by it.
    pub fn is_usable(&self) -> bool {
        self.low.is_finite()
            && self.mid.is_finite()
            && self.high.is_finite()
            && self.low > 0.0
            && self.low <= self.mid
            && self.mid <= self.high
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kb::ResultsIndex;
    use serde_json::json;

    /// `index/results.json` of a real release, as the knowledge base's compiler wrote it.
    fn published() -> ResultsIndex {
        serde_json::from_str(include_str!("../../tests/kb/edge-43/index/results.json")).unwrap()
    }

    fn row<'a>(index: &'a ResultsIndex, id: &str) -> &'a SpeedPrior {
        index
            .priors
            .iter()
            .find(|prior| prior.id == id)
            .unwrap_or_else(|| panic!("the published table has no `{id}`"))
    }

    #[test]
    fn the_published_table_reads_typed_and_keeps_its_order() {
        let index = published();
        assert_eq!(index.priors.len(), 19);
        // The order is the rule, so it is the file's and not the alphabet's.
        let ids: Vec<&str> = index.priors.iter().map(|prior| prior.id.as_str()).collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        assert_ne!(ids, sorted, "the compiler keeps the source file's order");
        assert_eq!(ids[0], "prior.nvidia-cuda.under-7g5.achieved");

        // Every row is usable, and every bandwidth row names its pool, as the schema requires.
        for prior in &index.priors {
            assert!(prior.range().is_usable(), "{}", prior.id);
            if matches!(
                prior.coefficient,
                PriorCoefficient::AchievedGbps | PriorCoefficient::BandwidthFraction
            ) {
                assert!(prior.pool.is_some(), "{}", prior.id);
            }
            assert_eq!(
                prior.of.is_some(),
                prior.coefficient == PriorCoefficient::BandwidthFraction,
                "{}: only a fraction names what it is a fraction of",
                prior.id
            );
        }
    }

    #[test]
    fn a_derived_row_carries_its_key_its_range_and_its_evidence() {
        let index = published();
        let prior = row(&index, "prior.nvidia-cuda.13g5-to-25g5.achieved");
        assert_eq!(prior.coefficient, PriorCoefficient::AchievedGbps);
        assert_eq!(prior.pool, Some(MemoryPool::Vram));
        assert_eq!(prior.backends, [Backend::Cuda12, Backend::Cuda13]);
        assert!(prior.when.is_some());
        let range = prior.range();
        assert_eq!((range.low, range.mid, range.high), (196.0, 508.0, 704.0));
        assert!(range.stated);
        assert_eq!(prior.spread, Some(SpreadKind::P10P90));
        assert_eq!(prior.rows, 23);
        assert_eq!(prior.basis, PriorBasis::Derived);
        assert!(prior.derived.is_some());
        assert_ne!(prior.sources.len(), 0);
    }

    #[test]
    fn the_one_proposal_has_no_rows_and_no_range_and_says_what_it_is_a_fraction_of() {
        let index = published();
        let proposals: Vec<&SpeedPrior> = index
            .priors
            .iter()
            .filter(|prior| prior.basis == PriorBasis::Proposal)
            .collect();
        assert_eq!(proposals.len(), 1);
        let prior = proposals[0];
        assert_eq!(prior.id, "prior.ram-cpu.fraction");
        assert_eq!(prior.coefficient, PriorCoefficient::BandwidthFraction);
        assert_eq!(prior.pool, Some(MemoryPool::Ram));
        assert_eq!(prior.rows, 0);
        assert_eq!(prior.backends, [], "it restricts by no backend");
        assert_eq!(prior.when, None);
        assert_eq!(
            prior.of.as_ref().map(FactPath::as_str),
            Some("memory.measured_bandwidth_gbps")
        );
        let range = prior.range();
        assert!(!range.stated, "nothing was measured, so there is no range");
        assert_eq!((range.low, range.mid, range.high), (0.6, 0.6, 0.6));
        assert!(prior.note.is_some(), "a proposal says that it is one");
        assert_eq!(prior.spread, None);
    }

    #[test]
    fn the_unified_row_is_a_fraction_of_another_fact_than_the_processor_row() {
        let index = published();
        let prior = row(&index, "prior.unified-metal.fraction");
        assert_eq!(prior.pool, Some(MemoryPool::Unified));
        assert_eq!(prior.backends, [Backend::Metal]);
        assert_eq!(
            prior.of.as_ref().map(FactPath::as_str),
            Some("memory.theoretical_bandwidth_gbps")
        );
    }

    #[test]
    fn a_row_takes_a_backend_it_names_and_any_backend_when_it_names_none() {
        let index = published();
        let named = row(&index, "prior.amd-vulkan.achieved");
        assert!(named.takes_backend(Some(Backend::Vulkan)));
        assert!(!named.takes_backend(Some(Backend::Rocm)));
        assert!(
            !named.takes_backend(None),
            "a row measured on named backends is not applied to a candidate with none stated"
        );
        assert!(named.takes_pool(MemoryPool::Vram));
        assert!(!named.takes_pool(MemoryPool::Ram));

        let open = row(&index, "prior.moe.factor");
        assert!(open.takes_backend(None));
        assert!(open.takes_backend(Some(Backend::Cpu)));
        assert!(
            open.takes_pool(MemoryPool::Unified),
            "it is about no pool in particular"
        );
    }

    #[test]
    fn what_the_schema_requires_is_required_and_a_closed_list_is_closed() {
        let good = json!({
            "id": "prior.example", "coefficient": "moe_factor", "value": 0.5, "rows": 0,
            "basis": "proposal"
        });
        assert!(serde_json::from_value::<SpeedPrior>(good.clone()).is_ok());
        for field in ["id", "coefficient", "value", "rows", "basis"] {
            let mut missing = good.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<SpeedPrior>(missing).is_err(),
                "`{field}` is required by the schema and was accepted as missing"
            );
        }
        for (field, word) in [
            ("coefficient", "luck"),
            ("basis", "guess"),
            ("pool", "disk"),
            ("spread", "sigma"),
        ] {
            let mut unknown = good.clone();
            unknown[field] = json!(word);
            assert!(
                serde_json::from_value::<SpeedPrior>(unknown).is_err(),
                "`{word}` is not a `{field}`"
            );
        }
        let mut backend = good.clone();
        backend["backends"] = json!(["warp"]);
        assert!(serde_json::from_value::<SpeedPrior>(backend).is_err());

        let mut newer = good;
        newer["something_new"] = json!(1);
        assert_eq!(
            serde_json::from_value::<SpeedPrior>(newer).unwrap().extra["something_new"],
            json!(1)
        );
    }

    /// A-F03-33's first half (D-F03-48): a prior's neutral references are read typed, a kind a
    /// later release adds is kept as a word, and none of them is an address.
    #[test]
    fn a_neutral_reference_is_read_typed_and_a_new_kind_is_kept_as_a_word() {
        let row: SpeedPrior = serde_json::from_value(json!({
            "id": "prior.card.rated.fraction", "coefficient": "bandwidth_fraction", "pool": "vram",
            "of": "summary.best_device_rated_bandwidth_gbps",
            "value": 0.73, "low": 0.64, "high": 0.80, "spread": "p10-p90", "rows": 12,
            "basis": "derived", "derived": "2026-11-19",
            "source_refs": [
                { "kind": "open-community-data", "ref": "prior.card.rated.fraction", "read": "2026-11-19" },
                { "kind": "open-community-data", "ref": "prior.card.rated.fraction", "read": "2026-11-20" },
                { "kind": "a-kind-not-known-yet", "ref": "prior.card.rated.fraction", "read": "2026-11-20" }
            ]
        }))
        .unwrap();
        assert!(
            row.sources.is_empty(),
            "a derived row may carry references alone"
        );
        assert_eq!(row.source_refs.len(), 3);
        assert_eq!(row.source_refs[0].kind, NeutralSource::OPEN_COMMUNITY_DATA);
        assert_eq!(row.source_refs[0].row, "prior.card.rated.fraction");
        assert_eq!(
            row.source_kinds(),
            ["open-community-data", "a-kind-not-known-yet"],
            "each kind once, in the row's order"
        );
        assert!(
            !row.extra.contains_key("source_refs"),
            "the member is read, not kept unread"
        );
        // Written back as the knowledge base wrote it.
        let written = serde_json::to_value(&row).unwrap();
        assert_eq!(
            written["source_refs"][0]["ref"],
            "prior.card.rated.fraction"
        );
        // A reference that lacks one of its three members is no reference.
        for member in ["kind", "ref", "read"] {
            let mut short =
                json!({ "kind": "open-community-data", "ref": "prior.x", "read": "2026-11-19" });
            short.as_object_mut().unwrap().remove(member);
            assert!(
                serde_json::from_value::<NeutralSource>(short).is_err(),
                "{member}"
            );
        }
    }

    /// D-F06-92: the fixed cost per token is a coefficient of the table, with its two members.
    #[test]
    fn the_fixed_cost_per_token_is_a_coefficient_with_its_reference_and_its_cap() {
        let row: SpeedPrior = serde_json::from_value(json!({
            "id": "prior.token-overhead", "coefficient": "token_overhead_ms",
            "reference_gb": 3.82, "max_share": 0.3,
            "value": 2.2, "low": 0.45, "high": 4.3, "spread": "range", "rows": 7,
            "basis": "derived", "derived": "2026-11-19",
            "source_refs": [{ "kind": "open-community-data", "ref": "prior.token-overhead", "read": "2026-11-19" }]
        }))
        .unwrap();
        assert_eq!(row.coefficient, PriorCoefficient::TokenOverheadMs);
        assert_eq!(row.coefficient.as_str(), "token_overhead_ms");
        assert_eq!((row.reference_gb, row.max_share), (Some(3.82), Some(0.3)));
        assert_eq!(row.extra.len(), 0);
        assert_eq!(row.pool, None, "it is about no pool in particular");
    }

    #[test]
    fn a_range_out_of_order_or_not_positive_is_not_usable() {
        let spread = |low: f64, mid: f64, high: f64| Spread {
            low,
            mid,
            high,
            stated: true,
        };
        assert!(!spread(0.8, 0.5, 0.2).is_usable());
        assert!(!spread(0.0, 0.5, 0.9).is_usable());
        assert!(!spread(f64::NAN, 0.5, 0.9).is_usable());
        assert!(spread(0.2, 0.5, 0.9).is_usable());
    }

    #[test]
    fn the_coefficients_of_the_other_slots_and_their_references_are_read() {
        for (coefficient, word) in [
            (PriorCoefficient::AsrRtfReference, "asr_rtf_reference"),
            (PriorCoefficient::TtsRtfReference, "tts_rtf_reference"),
            (
                PriorCoefficient::TtsTtfaReferenceMs,
                "tts_ttfa_reference_ms",
            ),
            (PriorCoefficient::ImgSReference, "img_s_reference"),
            (PriorCoefficient::VidSReference, "vid_s_reference"),
        ] {
            assert_eq!(coefficient.as_str(), word);
            assert_eq!(serde_json::to_value(coefficient).unwrap(), json!(word));
        }
        let row: SpeedPrior = serde_json::from_value(json!({
            "id": "prior.vid-s-cpu", "coefficient": "vid_s_reference", "backends": ["cpu"],
            "value": 1800.0, "rows": 0, "basis": "proposal",
            "reference_params_b": 5.0, "reference_pixels": 921_600.0,
            "reference_steps": 20.0, "reference_frames": 81.0,
            "note": "A proposal."
        }))
        .unwrap();
        assert_eq!(row.reference_frames, Some(81.0));
        assert!(row.extra.is_empty());
        // A row of a text coefficient states none of the three, and writes none.
        let text: SpeedPrior = serde_json::from_value(json!({
            "id": "prior.tg", "coefficient": "achieved_gbps", "value": 80.0, "rows": 4,
            "basis": "derived", "pool": "vram"
        }))
        .unwrap();
        let written = serde_json::to_value(&text).unwrap();
        for member in ["reference_pixels", "reference_steps", "reference_frames"] {
            assert!(
                !written.as_object().unwrap().contains_key(member),
                "{member}"
            );
        }
    }
}
