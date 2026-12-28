// SPDX-License-Identifier: Apache-2.0
//! JSON Schema generation for the knowledge-base shapes (spec F03, D-F03-21 and D-F03-24).
//!
//! The files under `schemas/kb/` are generated from [`all`]. From this milestone on the Rust
//! types are the source of truth for these shapes, and `ever-co/fire-kb/schema/1/` carries their
//! generated output rather than hand-written copies. `crates/fire-types/tests/kb_schema_drift.rs`
//! fails when a file here has drifted, and — when `FIRE_KB_SCHEMA_DIR` names a checkout of the
//! knowledge base's `schema/1/` — when the two repositories disagree about a contract point.

use schemars::{JsonSchema, Schema, schema_for};
use serde::{Deserialize, Serialize};

use crate::kb::article::{ArticleMeta, FixSignal, Section, SourceRef};
use crate::kb::classes::ClassRules;
use crate::kb::engine::EngineEntry;
use crate::kb::hosts::HostPolicy;
use crate::kb::index::{
    AdaptersIndex, ArticlesIndex, ArtifactsIndex, BenchIndex, BrainsIndex, ClassesIndex,
    IndexEnvelope, ModelsIndex, PolicyIndex, PromptsIndex, ProvidersIndex, RecipesIndex,
    ResultsIndex, ScanIndex, ServicesIndex,
};
use crate::kb::latest::LatestPointer;
use crate::kb::manifest::{BundleManifest, KeyIdHex, Sha256Hex};
use crate::kb::model::{FamilyEntry, ModelEntry};
use crate::kb::policy::{IntentsPolicy, LicencesPolicy, ResidencyPolicy, ThresholdsPolicy};
use crate::kb::predicate::Predicate;
use crate::kb::priors::SpeedPrior;
use crate::kb::schema_candidates;
use crate::kb::schema_recipes;
use crate::kb::state::{CurrentRelease, TrustRecord};
use crate::kb::time::{KbDate, KbTimestamp};
use crate::kb::vocab::{
    Arch, ArticleStatus, ArticleType, ConsentFlag, HostRole, IndexName, OsFamily, PinKind,
    SignaturePolicy, SignerRole, Slot, SupplyChain, Tier, TrustLevel,
};

/// The knowledge base's shared enumerations and patterns, for a consumer that needs only those.
///
/// It exists for its schema (`schemas/kb/kb-vocabulary.schema.json`); nothing writes it to a file.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct KbVocabulary {
    /// What an article is about.
    pub article_type: ArticleType,
    /// Whether an article is still offered.
    pub article_status: ArticleStatus,
    /// A modality slot.
    pub slot: Slot,
    /// Something the user must agree to.
    pub consent_flag: ConsentFlag,
    /// An operating system family.
    pub os_family: OsFamily,
    /// A processor architecture.
    pub arch: Arch,
    /// A machine's size inside its family.
    pub tier: Tier,
    /// What a downloadable thing is.
    pub pin_kind: PinKind,
    /// How well an artifact's origin is pinned.
    pub supply_chain: SupplyChain,
    /// What a host on the allowlist may be used for.
    pub host_role: HostRole,
    /// Which signatures a channel needs.
    pub signature_policy: SignaturePolicy,
    /// Who a signing key belongs to.
    pub signer_role: SignerRole,
    /// How a release's signatures were trusted.
    pub trust_level: TrustLevel,
    /// One of the fourteen compiled indices.
    pub index_name: IndexName,
    /// A point in time, as the knowledge base writes it.
    pub timestamp: KbTimestamp,
    /// A calendar date.
    pub date: KbDate,
    /// A SHA-256 digest.
    pub sha256: Sha256Hex,
    /// A minisign key id.
    pub key_id: KeyIdHex,
}

/// Every knowledge-base schema that is checked in, as `(file stem, schema)`. The file is
/// `schemas/kb/<file stem>.schema.json`.
pub fn all() -> Vec<(&'static str, Schema)> {
    vec![
        ("kb-manifest", schema_for!(BundleManifest)),
        ("kb-latest", schema_for!(LatestPointer)),
        ("kb-bench-profile", schema_for!(super::bench::BenchProfile)),
        ("kb-result-row", schema_for!(super::bench::ResultRow)),
        ("kb-predicate", schema_for!(Predicate)),
        ("kb-article-meta", schema_for!(ArticleMeta)),
        ("kb-section", schema_for!(Section)),
        ("kb-source-ref", schema_for!(SourceRef)),
        ("kb-fix-signal", schema_for!(FixSignal)),
        ("kb-class-rules", schema_for!(ClassRules)),
        ("kb-policy-hosts", schema_for!(HostPolicy)),
        ("kb-index-envelope", schema_for!(IndexEnvelope)),
        ("kb-index-articles", schema_for!(ArticlesIndex)),
        ("kb-index-recipes", schema_for!(RecipesIndex)),
        ("kb-index-models", schema_for!(ModelsIndex)),
        ("kb-index-artifacts", schema_for!(ArtifactsIndex)),
        ("kb-index-classes", schema_for!(ClassesIndex)),
        ("kb-index-policy", schema_for!(PolicyIndex)),
        ("kb-index-services", schema_for!(ServicesIndex)),
        ("kb-index-adapters", schema_for!(AdaptersIndex)),
        ("kb-index-bench", schema_for!(BenchIndex)),
        ("kb-index-scan", schema_for!(ScanIndex)),
        ("kb-index-providers", schema_for!(ProvidersIndex)),
        ("kb-index-brains", schema_for!(BrainsIndex)),
        ("kb-index-prompts", schema_for!(PromptsIndex)),
        ("kb-index-results", schema_for!(ResultsIndex)),
        ("kb-trust-record", schema_for!(TrustRecord)),
        ("kb-current-release", schema_for!(CurrentRelease)),
        ("kb-vocabulary", schema_for!(KbVocabulary)),
        // Specs F05 and F06: the shapes the catalog, the planner and the ranking read. The first
        // Each is typed to the knowledge base's own schema file, which stays the contract.
        ("kb-model-entry", schema_for!(ModelEntry)),
        ("kb-family-entry", schema_for!(FamilyEntry)),
        ("kb-policy-intents", schema_for!(IntentsPolicy)),
        // Spec F09: which slots stay loaded (D-F09-95).
        ("kb-policy-residency", schema_for!(ResidencyPolicy)),
        ("kb-policy-thresholds", schema_for!(ThresholdsPolicy)),
        ("kb-policy-licences", schema_for!(LicencesPolicy)),
        ("kb-speed-prior", schema_for!(SpeedPrior)),
        // Spec F06: the part of an engine's article the memory planner reads.
        ("kb-engine-entry", schema_for!(EngineEntry)),
        // Spec F01, §8: the unverified tier — the manifest's block and one line of a shard.
        (
            "kb-candidates-block",
            schema_for!(crate::kb::candidate::CandidatesBlock),
        ),
        (
            "kb-candidate-line",
            schema_for!(crate::kb::candidate::CandidateLine),
        ),
    ]
}

/// One thing the two repositories must agree about (spec F03, D-F03-24).
///
/// A generated schema and a hand-written one are never byte-identical, so the cross-repository
/// test compares meaning: the members of an enumeration, the required properties of a shape, the
/// pattern of a string type, and the optional properties this crate reads by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContractPoint {
    /// The members of an enumeration, sorted.
    Enumeration {
        /// What the enumeration is called in this crate.
        name: &'static str,
        /// The file in the knowledge base's `schema/1/` that carries it.
        file: &'static str,
        /// The JSON pointer to the enumeration inside that file.
        pointer: &'static str,
        /// The members, sorted.
        members: Vec<String>,
    },
    /// The required properties of an object shape, sorted.
    Required {
        /// What the shape is called in this crate.
        name: &'static str,
        /// The file in the knowledge base's `schema/1/` that carries it.
        file: &'static str,
        /// The JSON pointer to the shape inside that file.
        pointer: &'static str,
        /// The required property names, sorted.
        properties: Vec<String>,
    },
    /// The pattern of a string type.
    Pattern {
        /// What the type is called in this crate.
        name: &'static str,
        /// The file in the knowledge base's `schema/1/` that carries it.
        file: &'static str,
        /// The JSON pointer to the type inside that file.
        pointer: &'static str,
        /// The regular expression.
        pattern: String,
    },
    /// The properties of an object shape that this crate reads by name, sorted, where none of
    /// them is required.
    ///
    /// A `required` list says nothing about such a shape, and yet a key renamed on one side is as
    /// silent a break as any: the other side reads nothing and falls back. The knowledge base's
    /// schema must state every property listed here. It may state more: a key added there inside
    /// the major is not a break, and this crate does not read it until it is listed.
    Properties {
        /// What the shape is called in this crate.
        name: &'static str,
        /// The file in the knowledge base's `schema/1/` that carries it.
        file: &'static str,
        /// The JSON pointer to the shape's `properties` inside that file.
        pointer: &'static str,
        /// The property names this crate reads, sorted.
        properties: Vec<String>,
    },
    /// A **closed** object: what it requires and every property it has, both sorted.
    ///
    /// A type of this crate that follows such an object refuses a field it does not name, so
    /// the two property sets must be equal in both directions: a property the knowledge base
    /// adds and this crate does not name would make this Fire refuse a valid document, and one
    /// this crate names and the knowledge base does not state would never be written.
    Object {
        /// What the object is called in this crate.
        name: &'static str,
        /// The file in the knowledge base's `schema/1/` that carries it.
        file: &'static str,
        /// The JSON pointer to the object inside that file; empty for the file's own root. Its
        /// `required` and its `properties` are read under it. An object that states no
        /// `required` requires nothing.
        pointer: &'static str,
        /// The required property names, sorted.
        required: Vec<String>,
        /// Every property name, sorted.
        properties: Vec<String>,
    },
}

impl ContractPoint {
    /// The knowledge-base file and the pointer inside it that this point is checked against.
    pub const fn where_it_lives(&self) -> (&'static str, &'static str) {
        match self {
            Self::Enumeration { file, pointer, .. }
            | Self::Required { file, pointer, .. }
            | Self::Pattern { file, pointer, .. }
            | Self::Properties { file, pointer, .. }
            | Self::Object { file, pointer, .. } => (file, pointer),
        }
    }

    /// What the point is called in this crate.
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Enumeration { name, .. }
            | Self::Required { name, .. }
            | Self::Pattern { name, .. }
            | Self::Properties { name, .. }
            | Self::Object { name, .. } => name,
        }
    }
}

/// The enumerations both repositories must list the same members for:
/// the name in this crate, the file in `schema/1/`, the JSON pointer, and the members.
const ENUMERATIONS: [(&str, &str, &str, &[&str]); 62] = [
    // -- spec F06: what a term of an engine's buffers rests on --
    (
        "BufferBasis",
        "article-engine.schema.json",
        "/$defs/buffer_term/properties/basis/enum",
        &["published", "proposal", "measured"],
    ),
    (
        "Channel",
        "manifest.schema.json",
        "/$defs/channel/enum",
        &["edge", "beta", "stable"],
    ),
    (
        "SignaturePolicy",
        "manifest.schema.json",
        "/properties/signatures/properties/policy/enum",
        &["dev-or-maintainer-and-ci", "maintainer-and-ci"],
    ),
    (
        "ArticleType",
        "common.schema.json",
        "/$defs/article_type/enum",
        &[
            "engine", "runtime", "driver", "class", "family", "model", "guide", "tuning", "fix",
            "result", "brain", "provider",
        ],
    ),
    (
        "Slot",
        "common.schema.json",
        "/$defs/slot/enum",
        &[
            "text",
            "embeddings",
            "rerank",
            "stt",
            "tts",
            "image",
            "video",
            "realtime",
        ],
    ),
    (
        "ArticleStatus",
        "common.schema.json",
        "/$defs/status/enum",
        &["active", "experimental", "deprecated", "superseded"],
    ),
    (
        "ConsentFlag",
        "common.schema.json",
        "/$defs/consent_flag/enum",
        &[
            "licence",
            "large_download",
            "metered_network",
            "restricted_licence",
            "untested_model",
        ],
    ),
    (
        "OsFamily",
        "common.schema.json",
        "/$defs/os_family/enum",
        &["windows", "linux", "macos"],
    ),
    (
        "Arch",
        "common.schema.json",
        "/$defs/arch/enum",
        &["x86_64", "arm64"],
    ),
    (
        "Tier",
        "common.schema.json",
        "/$defs/tier/enum",
        &["xs", "s", "m", "l", "xl", "xxl"],
    ),
    (
        "SupplyChain",
        "common.schema.json",
        "/$defs/supply_chain/enum",
        &[
            "signed-feed",
            "hashed-archive",
            "locked-wheels",
            "image-digest",
        ],
    ),
    (
        "SafetyClass",
        "common.schema.json",
        "/$defs/safety_class/enum",
        &["S0", "S1", "S2", "S3", "S4"],
    ),
    (
        "PinKind",
        "artifacts.schema.json",
        "/$defs/pin/properties/kind/enum",
        &[
            "engine-archive",
            "runtime-archive",
            "driver-installer",
            "model-file",
            "python-lock",
            "container-image",
            "tool",
            "bench-input",
            "repo-key",
        ],
    ),
    (
        "HostRole",
        "policy-hosts.schema.json",
        "/properties/hosts/items/properties/role/enum",
        &["download", "redirect", "registry"],
    ),
    // -- specs F05 and F06: the model entry, the family and the policy files --
    (
        "SizeClass",
        "article-model.schema.json",
        "/properties/size_class/enum",
        &["tiny", "small", "medium", "large", "moe", "xl-moe"],
    ),
    (
        "SizeClass (quantisation floors)",
        "policy-intents.schema.json",
        "/properties/intents/items/properties/quant_floors/propertyNames/enum",
        &["tiny", "small", "medium", "large", "moe", "xl-moe"],
    ),
    // -- spec F06 §13: who measured a quality score, on the row and in the policy's factors --
    (
        "QualityBasis",
        "article-model.schema.json",
        "/properties/quality/items/properties/basis/enum",
        &["publisher", "third_party", "measured"],
    ),
    (
        "QualityBasis (basis factors)",
        "policy-intents.schema.json",
        "/properties/quality/properties/basis_factors/propertyNames/enum",
        &["publisher", "third_party", "measured"],
    ),
    (
        "AttentionKind",
        "article-model.schema.json",
        "/properties/architecture/properties/attention/items/properties/type/enum",
        &["full", "linear", "sliding"],
    ),
    (
        "ArtifactTrust",
        "article-model.schema.json",
        "/properties/artifacts/items/properties/trust/enum",
        &["vendor", "maintainer-mirror", "community"],
    ),
    (
        "Modality",
        "article-model.schema.json",
        "/$defs/modality_list/items/enum",
        // `embedding` and `score`: the knowledge base's K07 (D-K07-18), read first here.
        &["text", "image", "audio", "video", "embedding", "score"],
    ),
    (
        "Reasoning",
        "article-model.schema.json",
        "/$defs/capabilities/properties/reasoning/enum",
        &["none", "always", "toggle"],
    ),
    (
        "KbModelFormat",
        "common.schema.json",
        "/$defs/model_format/enum",
        &[
            "gguf",
            "ggml",
            "safetensors",
            "mlx",
            "onnx",
            "openvino-ir",
            "ctranslate2",
        ],
    ),
    (
        "Commercial",
        "common.schema.json",
        "/$defs/licence_block/properties/commercial/enum",
        &["yes", "no", "limited"],
    ),
    (
        "LicenceBoundary",
        "common.schema.json",
        "/$defs/licence_block/properties/boundary/enum",
        &["none", "separate-process"],
    ),
    (
        "Restriction",
        "common.schema.json",
        "/$defs/restriction/enum",
        &[
            "none",
            "copyleft",
            "use-policy",
            "business-restricted",
            "revenue-capped",
            "territorial",
            "non-commercial",
            "research-only",
        ],
    ),
    (
        "LicenceClass",
        "common.schema.json",
        "/$defs/licence_class/enum",
        &[
            "permissive",
            "copyleft",
            "use-policy",
            "business-restricted",
            "revenue-capped",
            "territorial",
            "non-commercial",
            "research-only",
            "mixed",
        ],
    ),
    (
        "Intent",
        "common.schema.json",
        "/$defs/intent/enum",
        &["fastest", "faster", "balanced", "smarter", "smartest"],
    ),
    (
        "FamilyAttention",
        "article-family.schema.json",
        "/properties/architecture/properties/attention/enum",
        &["full", "hybrid", "linear", "sliding", "mixed"],
    ),
    (
        "LicenceUi",
        "policy-licences.schema.json",
        "/properties/classes/items/properties/ui/enum",
        &["none", "notice", "accept", "off-by-default"],
    ),
    // -- spec F03, D-F03-45: the fact table's enumerations are the probe's own (the knowledge
    // base's R-K02-1). `cpu.isa` is the adapter's list of flags, not an enumeration of the probe,
    // and is not here. --
    (
        "BackendStatus",
        "machine-profile.schema.json",
        "/$defs/backend_state/enum",
        &["ok", "blocked", "missing", "not_applicable", "unknown"],
    ),
    (
        "MemoryPressure",
        "machine-profile.schema.json",
        "/properties/memory/properties/pressure/enum",
        &["normal", "warning", "critical"],
    ),
    (
        "ComputeMode",
        "machine-profile.schema.json",
        "/properties/gpus/items/properties/compute_mode/enum",
        &[
            "default",
            "exclusive_thread",
            "exclusive_process",
            "prohibited",
        ],
    ),
    (
        "MeasurementKind",
        "machine-profile.schema.json",
        "/properties/measurements/properties/entries/items/properties/kind/enum",
        &[
            "memory_bandwidth",
            "disk_sequential_read",
            "disk_random_read",
            "gpu_memory_budget",
            "gpu_allocation",
            "download_speed",
        ],
    ),
    (
        "MeasurementUnit",
        "machine-profile.schema.json",
        "/properties/measurements/properties/entries/items/properties/unit/enum",
        &["gbps", "mbps", "iops", "bytes"],
    ),
    (
        "LibcFamily",
        "machine-profile.schema.json",
        "/properties/os/properties/libc/enum",
        &["glibc", "musl", "other"],
    ),
    (
        "HypervisorVendor",
        "machine-profile.schema.json",
        "/properties/os/properties/hypervisor_vendor/enum",
        &[
            "microsoft",
            "kvm",
            "vmware",
            "xen",
            "qemu",
            "parallels",
            "virtualbox",
            "apple",
            "other",
        ],
    ),
    (
        "CloudProvider",
        "machine-profile.schema.json",
        "/properties/os/properties/cloud_provider/enum",
        &[
            "aws",
            "azure",
            "gcp",
            "oracle_cloud",
            "hetzner",
            "digital_ocean",
            "scaleway",
            "other",
        ],
    ),
    (
        "ContainerRuntime",
        "machine-profile.schema.json",
        "/properties/os/properties/container/properties/runtime/enum",
        &["docker", "podman", "containerd", "kubernetes", "other"],
    ),
    (
        "ContainerRuntime (installed)",
        "machine-profile.schema.json",
        "/properties/os/properties/container/properties/installed/items/enum",
        &["docker", "podman", "containerd", "kubernetes", "other"],
    ),
    (
        "PkgManager (package managers)",
        "machine-profile.schema.json",
        "/properties/os/properties/package_managers/items/enum",
        &["apt", "dnf", "pacman", "zypper", "brew", "winget"],
    ),
    (
        "RuntimeStatus",
        "machine-profile.schema.json",
        "/$defs/runtime_status/enum",
        &["present", "missing"],
    ),
    (
        "CpuVendor",
        "machine-profile.schema.json",
        "/properties/cpu/properties/vendor/enum",
        &[
            "intel", "amd", "apple", "qualcomm", "arm", "ampere", "other",
        ],
    ),
    (
        "MemoryKind",
        "machine-profile.schema.json",
        "/properties/memory/properties/kind/enum",
        &[
            "ddr3", "ddr4", "ddr5", "lpddr4", "lpddr4x", "lpddr5", "lpddr5x", "hbm2", "hbm3",
            "other",
        ],
    ),
    (
        "GpuKind",
        "machine-profile.schema.json",
        "/properties/gpus/items/properties/kind/enum",
        &["discrete", "integrated", "virtual", "unknown"],
    ),
    (
        "DriverModel",
        "machine-profile.schema.json",
        "/properties/gpus/items/properties/driver/properties/model/enum",
        &["wddm", "tcc", "mcdm", "open", "proprietary"],
    ),
    // -- spec F02, D-F02-78, D-F02-79: the probe's facts (`KR-FPROBE-5`, `6`) --
    (
        "DriverPackaging",
        "machine-profile.schema.json",
        "/properties/gpus/items/properties/driver/properties/packaging/enum",
        &["dch", "standard"],
    ),
    (
        "DriverProvider",
        "machine-profile.schema.json",
        "/properties/gpus/items/properties/driver/properties/provider/enum",
        &["card_maker", "computer_maker", "microsoft", "other"],
    ),
    (
        "UserModeIntegrity",
        "machine-profile.schema.json",
        "/properties/os/properties/code_integrity/properties/user_mode/enum",
        &["off", "audit", "enforced"],
    ),
    (
        "SmartAppControl",
        "machine-profile.schema.json",
        "/properties/os/properties/code_integrity/properties/smart_app_control/enum",
        &["off", "evaluation", "on"],
    ),
    (
        "GpuLinkKind",
        "machine-profile.schema.json",
        "/properties/gpus/items/properties/links/items/properties/kind/enum",
        &["nvlink", "xgmi"],
    ),
    (
        "StorageMedia",
        "machine-profile.schema.json",
        "/$defs/storage_volume/properties/media/enum",
        &["ssd", "hdd", "unknown"],
    ),
    (
        "StorageBus",
        "machine-profile.schema.json",
        "/$defs/storage_volume/properties/bus/enum",
        &["nvme", "sata", "usb", "sd", "virtual", "network", "unknown"],
    ),
    (
        "StorageRole",
        "machine-profile.schema.json",
        "/$defs/storage_volume/properties/holds/items/enum",
        &["system", "state_root", "model_store", "temp"],
    ),
    (
        "FormFactor",
        "machine-profile.schema.json",
        "/properties/power/properties/form_factor/enum",
        &[
            "laptop", "desktop", "server", "tablet", "handheld", "vm", "unknown",
        ],
    ),
    (
        "PowerPlan",
        "machine-profile.schema.json",
        "/properties/power/properties/plan/enum",
        &["power_saver", "balanced", "performance", "other"],
    ),
    (
        "ThermalState",
        "machine-profile.schema.json",
        "/properties/power/properties/thermal_state/enum",
        &["nominal", "fair", "serious", "critical"],
    ),
    // -- spec F06: the estimator's prior table --
    (
        "PriorCoefficient",
        "result-priors.schema.json",
        "/$defs/prior/properties/coefficient/enum",
        &[
            "achieved_gbps",
            "bandwidth_fraction",
            "moe_factor",
            "pp_reference_tps",
            "pp_depth_slope",
            "moe_pp_factor",
            // The five of the other slots (spec F06, D-F06-68; the knowledge base's D-K07-23),
            // read first here.
            "asr_rtf_reference",
            "tts_rtf_reference",
            "tts_ttfa_reference_ms",
            "img_s_reference",
            "vid_s_reference",
            // The fixed cost per token (spec F06, D-F06-92; the knowledge base's D-K14-15),
            // read first here.
            "token_overhead_ms",
        ],
    ),
    (
        "MemoryPool",
        "result-priors.schema.json",
        "/$defs/prior/properties/pool/enum",
        &["vram", "unified", "ram"],
    ),
    (
        "PriorBasis",
        "result-priors.schema.json",
        "/$defs/prior/properties/basis/enum",
        // `measured`: spec F18, D-F18-20 (`AR-F06-42`, the knowledge base's `KR-81`), read
        // first here — the knowledge base may write it only once Fire's `develop` reads it.
        &["derived", "proposal", "measured"],
    ),
    (
        "SpreadKind",
        "result-priors.schema.json",
        "/$defs/prior/properties/spread/enum",
        &["p10-p90", "range"],
    ),
    (
        "Backend",
        "common.schema.json",
        "/$defs/backend/enum",
        &[
            "cpu",
            "cuda12",
            "cuda13",
            "ollama-cuda",
            "rocm",
            "vulkan",
            "sycl",
            "metal",
            "directml",
            "openvino",
        ],
    ),
];

/// The shapes both repositories must require the same properties of.
///
/// An entry is the set the **knowledge base** requires, which is what an author has to write.
/// Fire requires the same, with one deliberate exception: `ClassRules.best_device` is optional
/// here, so that a release compiled before that section existed still loads and says what is
/// missing instead of being refused whole (spec F03, D-F03-41). The leniency has a test of its
/// own in `kb::classes`, so it cannot be lost by accident.
const REQUIRED: [(&str, &str, &str, &[&str]); 40] = [
    // -- spec F06: a term of an engine's buffers --
    (
        "BufferTerm",
        "article-engine.schema.json",
        "/$defs/buffer_term/required",
        &["id", "basis"],
    ),
    (
        "BundleManifest",
        "manifest.schema.json",
        "/required",
        &[
            "schema",
            "channel",
            "release",
            "created",
            "expires",
            "min_fire_version",
            "source",
            "hosts",
            "bundle",
            "files",
            "artifacts_index",
            "keys",
            "signatures",
        ],
    ),
    (
        "BundleArchive",
        "manifest.schema.json",
        "/properties/bundle/required",
        &["name", "sha256", "bytes", "unpacked_bytes"],
    ),
    (
        "BundleFile",
        "manifest.schema.json",
        "/properties/files/items/required",
        &["path", "sha256", "bytes"],
    ),
    (
        "LatestPointer",
        "latest.schema.json",
        "/required",
        &[
            "schema",
            "major",
            "channel",
            "release",
            "tag",
            "bundle",
            "manifest",
            "signature",
            "manifest_sha256",
            "created",
            "expires",
        ],
    ),
    (
        "ClassRules",
        "class-rules.schema.json",
        "/required",
        &[
            "rules_version",
            // Required of an author, optional to Fire: see this table's own note.
            "best_device",
            "usable_model_memory",
            "tiers",
            "families",
            "tags",
            "sources",
            "reviewed",
        ],
    ),
    (
        "Section",
        "index-articles.schema.json",
        "/properties/items/items/properties/sections/items/required",
        &["heading", "anchor", "text", "tokens"],
    ),
    (
        "ArticleEntry",
        "index-articles.schema.json",
        "/properties/items/items/required",
        &["id", "type", "path", "meta", "brief_tokens", "sections"],
    ),
    (
        "RecipeEntry",
        "index-recipes.schema.json",
        "/properties/items/items/required",
        &["path", "recipe", "safety", "consent", "variants"],
    ),
    (
        "RecipeVariantFacts",
        "index-recipes.schema.json",
        "/properties/items/items/properties/variants/items/required",
        &[
            "id",
            "safety",
            "consent",
            "second_reviewer",
            "downloads",
            "download_bytes",
        ],
    ),
    (
        "ArtifactEntry",
        "index-data.schema.json",
        "/$defs/artifacts/properties/items/items/required",
        &["group", "pin", "bundle_path"],
    ),
    (
        "ArtifactPin",
        "artifacts.schema.json",
        "/$defs/pin/required",
        &["id", "kind", "bytes", "sha256", "licence", "supply_chain"],
    ),
    (
        "HostEntry",
        "policy-hosts.schema.json",
        "/properties/hosts/items/required",
        &["host", "role"],
    ),
    (
        "ExactResult",
        "index-data.schema.json",
        "/$defs/results/properties/exact/items/required",
        &[
            "device",
            "engine",
            "build_family",
            "backend",
            "artifact",
            "test",
            "depth_bucket",
            "median",
            "count",
        ],
    ),
    // -- specs F05 and F06: the model entry, the family and the policy files --
    (
        "ModelEntry",
        "article-model.schema.json",
        "/required",
        &[
            "id",
            "type",
            "title",
            "brief",
            "sources",
            "reviewed",
            "family",
            "slot",
            "hub",
            "licence",
            "gated",
            "modalities",
            "params",
            "artifacts",
            "size_class",
            "verified",
        ],
    ),
    (
        // What the schema adds for a text model. Fire keeps both optional in the type, because
        // the other slots have neither, and the catalog reports a text model that lacks one.
        "ModelEntry (text)",
        "article-model.schema.json",
        "/then/required",
        &["context", "architecture"],
    ),
    (
        "ModelHub",
        "article-model.schema.json",
        "/properties/hub/required",
        &["repo", "revision"],
    ),
    (
        "ModelLicence",
        "article-model.schema.json",
        "/properties/licence/required",
        &["commercial", "restricted"],
    ),
    (
        "Modalities",
        "article-model.schema.json",
        "/properties/modalities/required",
        &["input", "output"],
    ),
    (
        "ModelParams",
        "article-model.schema.json",
        "/properties/params/required",
        &["total_b", "active_b", "moe"],
    ),
    (
        "ModelContext",
        "article-model.schema.json",
        "/properties/context/required",
        &["native"],
    ),
    (
        "ModelArchitecture",
        "article-model.schema.json",
        "/properties/architecture/required",
        &["layers", "attention"],
    ),
    (
        "AttentionGroup",
        "article-model.schema.json",
        "/properties/architecture/properties/attention/items/required",
        &["type", "layers"],
    ),
    (
        "ModelArtifact",
        "article-model.schema.json",
        "/properties/artifacts/items/required",
        &["artifact", "format", "trust", "engines"],
    ),
    (
        "FamilyEntry",
        "article-family.schema.json",
        "/required",
        &[
            "id",
            "type",
            "title",
            "brief",
            "sources",
            "reviewed",
            "vendor",
            "licence_class",
            "sizes",
        ],
    ),
    (
        "FamilyArchitecture",
        "article-family.schema.json",
        "/properties/architecture/required",
        &["attention"],
    ),
    (
        "EngineSupport",
        "article-family.schema.json",
        "/properties/engine_support/items/required",
        &["engine", "since"],
    ),
    (
        "IntentsPolicy",
        "policy-intents.schema.json",
        "/required",
        &["intents", "sources", "reviewed"],
    ),
    (
        "IntentPolicy",
        "policy-intents.schema.json",
        "/properties/intents/items/required",
        &["id", "preference"],
    ),
    (
        "WorkloadPolicy",
        "policy-intents.schema.json",
        "/properties/workloads/items/required",
        &["id"],
    ),
    (
        "ThresholdsPolicy",
        "policy-thresholds.schema.json",
        "/required",
        &["sources", "reviewed"],
    ),
    (
        "LicencesPolicy",
        "policy-licences.schema.json",
        "/required",
        &["classes", "sources", "reviewed"],
    ),
    (
        "LicenceClassPolicy",
        "policy-licences.schema.json",
        "/properties/classes/items/required",
        &["id", "ui", "describe"],
    ),
    (
        "RestrictedSpdx",
        "policy-licences.schema.json",
        "/properties/restricted_spdx/items/required",
        &["spdx", "restricted"],
    ),
    // -- spec F06: the estimator's prior table --
    (
        "SpeedPrior",
        "result-priors.schema.json",
        "/$defs/prior/required",
        &["id", "coefficient", "value", "rows", "basis"],
    ),
    // -- spec F03 §12.2 and §12.3: what a prior rests on, and the card table --
    (
        "NeutralSource",
        "result-priors.schema.json",
        "/$defs/prior/properties/source_refs/items/required",
        &["kind", "ref", "read"],
    ),
    (
        "CardPci",
        "class-cards.schema.json",
        "/$defs/card/properties/pci/required",
        &["vendor_id", "device_ids"],
    ),
    // -- spec F06 §18.1: the fill label (D-F06-94) --
    (
        "FillLabel",
        "policy-thresholds.schema.json",
        "/properties/fill_labels/items/required",
        &["id"],
    ),
    // -- spec F09 §16: which slots stay loaded (D-F09-95) --
    (
        "ResidencyPolicy",
        "policy-residency.schema.json",
        "/required",
        &["rules", "sources", "reviewed"],
    ),
    (
        "ResidencyRule",
        "policy-residency.schema.json",
        "/properties/rules/items/required",
        &["id", "when", "resident", "on_demand"],
    ),
];

/// The string types both repositories must use the same pattern for.
const PATTERNS: [(&str, &str, &str, &str); 4] = [
    (
        "Sha256Hex",
        "manifest.schema.json",
        "/$defs/sha256/pattern",
        "^[0-9a-f]{64}$",
    ),
    (
        "KeyIdHex",
        "manifest.schema.json",
        "/$defs/key_id/pattern",
        "^[0-9A-F]{16}$",
    ),
    (
        "KbTimestamp",
        "common.schema.json",
        "/$defs/timestamp/pattern",
        "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$",
    ),
    (
        "FactPath",
        "predicate.schema.json",
        "/$defs/fact_path/pattern",
        crate::kb::predicate::FACT_PATH_PATTERN,
    ),
];

/// The shapes whose optional properties this crate reads by name:
/// the name in this crate, the file in `schema/1/`, the JSON pointer to the shape's `properties`,
/// and the names.
const PROPERTIES: [(&str, &str, &str, &[&str]); 9] = [
    // -- spec F06: a row of the prior table, every member this crate reads by name; and the
    // card table's row, whose other members (its memory, its basis, its sources) are kept and
    // not read (spec F03, D-F03-48, D-F03-49) --
    (
        "SpeedPrior (every member read)",
        "result-priors.schema.json",
        "/$defs/prior/properties",
        &[
            "id",
            "coefficient",
            "pool",
            "backends",
            "when",
            "of",
            "value",
            "low",
            "high",
            "spread",
            "rows",
            "basis",
            "reference_params_b",
            "reference_pixels",
            "reference_steps",
            "reference_frames",
            "reference_gb",
            "max_share",
            "sources",
            "source_refs",
            "derived",
            "note",
        ],
    ),
    (
        "CardRow (what the lookup reads)",
        "class-cards.schema.json",
        "/$defs/card/properties",
        &["pci", "vram_gib", "name", "form", "rated_bandwidth_gbps"],
    ),
    (
        "ThresholdsPolicy (what the planner reads)",
        "policy-thresholds.schema.json",
        "/properties",
        &[
            "large_download_bytes",
            "tuning",
            "re_estimate_margin_percent",
            "headroom",
            "review_interval_days",
            "fill_labels",
            "sources",
            "reviewed",
        ],
    ),
    // -- spec F06: an engine's buffers (D-F06-11). The engine article is the knowledge
    // base's, and this crate reads one key of it. --
    (
        "EngineEntry (what the planner reads)",
        "article-engine.schema.json",
        "/properties",
        &["id", "buffers", "pinned_off"],
    ),
    (
        "BufferTerm",
        "article-engine.schema.json",
        "/$defs/buffer_term/properties",
        &[
            "id",
            "gib",
            "bytes_per_vocab_entry",
            "rows_per_sequence",
            "snapshots_per_sequence",
            "tokens_per_sliding_cache",
            "sliding_cache_multiple",
            "basis",
            "rows",
            "note",
            "slots",
        ],
    ),
    // -- specs F04 and F05: a pin. The pin's object is closed in the knowledge base and open
    // here (`extra` keeps what another spec owns), so the check is that every field this crate
    // reads by name is one the schema states. --
    (
        "ArtifactPin",
        "artifacts.schema.json",
        "/$defs/pin/properties",
        &[
            "id",
            "kind",
            "urls",
            "image",
            "kb_file",
            "bytes",
            "sha256",
            "licence",
            "supply_chain",
            "restricted",
            "requires_acceptance",
            "gated",
            "format",
            "unpacked_bytes",
            "entries",
            "media",
        ],
    ),
    // -- spec F06: one margin for each place a model can sit (D-F06-7) --
    (
        "Headroom",
        "policy-thresholds.schema.json",
        "/properties/headroom/properties",
        &["vram_gib", "unified_gib", "processor_gib", "ram_gib"],
    ),
    // -- spec F06 §13: what a model is for, and how a quality score is read (D-F06-44,
    // D-F06-45) --
    (
        "WorkloadPolicy",
        "policy-intents.schema.json",
        "/properties/workloads/items/properties",
        &[
            "id",
            "task",
            "default",
            "min_context",
            "sequences",
            "requires_tools",
            // What a person reads to choose one (`KR-63`).
            "title",
            "summary",
            // The slot it is a workload of (spec F09, D-F09-94; D-K07-27), read first here.
            "slot",
        ],
    ),
    (
        "QualityPolicy",
        "policy-intents.schema.json",
        "/properties/quality/properties",
        // `metric_kinds`: the knowledge base's D-K07-26, read first here.
        &[
            "metrics",
            "basis_factors",
            "retention_metrics",
            "metric_kinds",
        ],
    ),
];

/// What the two repositories are checked against (D-F03-24).
///
/// Each point names the knowledge-base file and the pointer inside it that must agree with this
/// crate. The list grows as more shapes move here; a shape the knowledge base still owns is
/// deliberately absent.
pub fn contract_points() -> Vec<ContractPoint> {
    let enumerations =
        ENUMERATIONS.iter().map(
            |(name, file, pointer, members)| ContractPoint::Enumeration {
                name,
                file,
                pointer,
                members: sorted(members),
            },
        );
    let required =
        REQUIRED.iter().map(
            |(name, file, pointer, properties)| ContractPoint::Required {
                name,
                file,
                pointer,
                properties: sorted(properties),
            },
        );
    let patterns = PATTERNS
        .iter()
        .map(|(name, file, pointer, pattern)| ContractPoint::Pattern {
            name,
            file,
            pointer,
            pattern: (*pattern).to_owned(),
        });
    let properties =
        PROPERTIES.iter().map(
            |(name, file, pointer, properties)| ContractPoint::Properties {
                name,
                file,
                pointer,
                properties: sorted(properties),
            },
        );
    // The recipe, the service definition and the adapter (specs F04 and F10): closed shapes,
    // tabled in a module of their own.
    let recipe_enumerations =
        schema_recipes::ENUMERATIONS
            .iter()
            .map(
                |(name, file, pointer, members)| ContractPoint::Enumeration {
                    name,
                    file,
                    pointer,
                    members: sorted(members),
                },
            );
    let recipe_objects = schema_recipes::OBJECTS
        .iter()
        .chain(schema_recipes::OBJECTS_ELSEWHERE.iter())
        .map(
            |(name, file, pointer, required, properties)| ContractPoint::Object {
                name,
                file,
                pointer,
                required: sorted(required),
                properties: sorted(properties),
            },
        );
    let recipe_patterns = schema_recipes::PATTERNS
        .iter()
        .map(|(name, file, pointer, pattern)| ContractPoint::Pattern {
            name,
            file,
            pointer,
            pattern: (*pattern).to_owned(),
        });
    enumerations
        .chain(required)
        .chain(patterns)
        .chain(properties)
        .chain(recipe_enumerations)
        .chain(recipe_objects)
        .chain(recipe_patterns)
        .chain(tier_points())
        .collect()
}

/// The contract points of the unverified tier (spec F01, §8): the manifest's block and a line of
/// a shard, both closed shapes.
fn tier_points() -> Vec<ContractPoint> {
    let enumerations =
        schema_candidates::ENUMERATIONS
            .iter()
            .map(
                |(name, file, pointer, members)| ContractPoint::Enumeration {
                    name,
                    file,
                    pointer,
                    members: sorted(members),
                },
            );
    let objects =
        schema_candidates::OBJECTS
            .iter()
            .map(
                |(name, file, pointer, required, properties)| ContractPoint::Object {
                    name,
                    file,
                    pointer,
                    required: sorted(required),
                    properties: sorted(properties),
                },
            );
    let patterns = schema_candidates::PATTERNS
        .iter()
        .map(|(name, file, pointer, pattern)| ContractPoint::Pattern {
            name,
            file,
            pointer,
            pattern: (*pattern).to_owned(),
        });
    enumerations.chain(objects).chain(patterns).collect()
}

fn sorted(values: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = values.iter().map(|value| (*value).to_owned()).collect();
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_schema_renders_and_names_are_unique() {
        let schemas = all();
        let mut names: Vec<_> = schemas.iter().map(|(name, _)| *name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), schemas.len());
        for (name, schema) in &schemas {
            let text = crate::schema::render(schema);
            assert!(text.ends_with("}\n"), "{name}");
            assert!(text.contains("\"$schema\""), "{name}");
        }
    }

    #[test]
    fn the_manifest_schema_carries_its_patterns_and_its_policy_values() {
        let text = crate::schema::render(&schema_for!(BundleManifest));
        assert!(text.contains("^[0-9a-f]{64}$"));
        assert!(text.contains("^[0-9A-F]{16}$"));
        assert!(text.contains("dev-or-maintainer-and-ci"));
        assert!(text.contains("maintainer-and-ci"));
    }

    #[test]
    fn the_contract_points_name_a_file_and_a_pointer_each() {
        let points = contract_points();
        assert_eq!(
            points.len(),
            ENUMERATIONS.len()
                + REQUIRED.len()
                + PATTERNS.len()
                + PROPERTIES.len()
                + schema_recipes::ENUMERATIONS.len()
                + schema_recipes::OBJECTS.len()
                + schema_recipes::OBJECTS_ELSEWHERE.len()
                + schema_recipes::PATTERNS.len()
                + schema_candidates::ENUMERATIONS.len()
                + schema_candidates::OBJECTS.len()
                + schema_candidates::PATTERNS.len()
        );
        assert!(points.len() >= 25);
        let mut places = std::collections::BTreeSet::new();
        for point in &points {
            let (file, pointer) = point.where_it_lives();
            assert!(file.ends_with(".schema.json"), "{file}");
            // Only a closed object may be a file's own root.
            let is_root_object =
                pointer.is_empty() && matches!(point, ContractPoint::Object { .. });
            assert!(pointer.starts_with('/') || is_root_object, "{pointer}");
            assert_ne!(point.name(), "");
            // No place is tabled twice: two entries for one pointer would be two statements.
            assert!(
                places.insert((file, pointer)),
                "{file}{pointer} is tabled twice"
            );
        }
    }

    #[test]
    fn the_contract_lists_the_same_members_as_the_types() {
        let members = |name: &str| -> Vec<String> {
            ENUMERATIONS
                .iter()
                .find(|(enum_name, ..)| *enum_name == name)
                .map(|(.., values)| sorted(values))
                .unwrap_or_default()
        };
        assert_eq!(
            members("SignaturePolicy"),
            sorted(&[
                SignaturePolicy::DevOrMaintainerAndCi.as_str(),
                SignaturePolicy::MaintainerAndCi.as_str(),
            ])
        );
        assert_eq!(
            members("HostRole"),
            sorted(&[
                HostRole::Download.as_str(),
                HostRole::Redirect.as_str(),
                HostRole::Registry.as_str(),
            ])
        );
        assert_eq!(
            members("Tier"),
            sorted(&[
                Tier::Xs.as_str(),
                Tier::S.as_str(),
                Tier::M.as_str(),
                Tier::L.as_str(),
                Tier::Xl.as_str(),
                Tier::Xxl.as_str(),
            ])
        );
    }

    /// Every string a generated schema allows for an enumeration: its `enum` members and the
    /// `const` of each documented variant.
    fn members_of(schema: &Schema) -> Vec<String> {
        fn walk(value: &serde_json::Value, out: &mut Vec<String>) {
            match value {
                serde_json::Value::Object(fields) => {
                    for (key, inner) in fields {
                        match (key.as_str(), inner) {
                            ("const", serde_json::Value::String(member)) => {
                                out.push(member.clone());
                            }
                            ("enum", serde_json::Value::Array(members)) => out.extend(
                                members
                                    .iter()
                                    .filter_map(|member| member.as_str().map(str::to_owned)),
                            ),
                            _ => walk(inner, out),
                        }
                    }
                }
                serde_json::Value::Array(items) => {
                    for item in items {
                        walk(item, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        walk(schema.as_value(), &mut out);
        out.sort();
        out.dedup();
        out
    }

    fn table_members(name: &str) -> Vec<String> {
        ENUMERATIONS
            .iter()
            .find(|(enum_name, ..)| *enum_name == name)
            .map_or_else(
                || panic!("{name} is not in the table"),
                |(.., values)| sorted(values),
            )
    }

    fn table_required(name: &str) -> Vec<String> {
        REQUIRED
            .iter()
            .find(|(shape, ..)| *shape == name)
            .map_or_else(
                || panic!("{name} is not in the table"),
                |(.., values)| sorted(values),
            )
    }

    /// The `required` list a generated schema states for the shape at its root.
    fn required_of(schema: &Schema) -> Vec<String> {
        let mut out: Vec<String> = schema
            .as_value()
            .get("required")
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        out.sort();
        out
    }

    #[test]
    fn the_model_and_policy_enumerations_in_the_table_are_the_types_own() {
        // The table is what the cross-repository test compares with the knowledge base's schema.
        // This is the other half: the table and the Rust types cannot drift apart either, so a
        // member added to one of them and not the other fails here before it fails anywhere else.
        use crate::kb::model::{
            ArtifactTrust, AttentionKind, Commercial, FamilyAttention, KbModelFormat,
            LicenceBoundary, LicenceClass, Modality, Reasoning, Restriction, SizeClass,
        };
        use crate::kb::policy::LicenceUi;
        use crate::kb::priors::{Backend, MemoryPool, PriorBasis, PriorCoefficient, SpreadKind};

        assert_eq!(
            members_of(&schema_for!(SizeClass)),
            table_members("SizeClass")
        );
        assert_eq!(
            members_of(&schema_for!(SizeClass)),
            table_members("SizeClass (quantisation floors)")
        );
        assert_eq!(
            members_of(&schema_for!(AttentionKind)),
            table_members("AttentionKind")
        );
        assert_eq!(
            members_of(&schema_for!(ArtifactTrust)),
            table_members("ArtifactTrust")
        );
        assert_eq!(
            members_of(&schema_for!(Modality)),
            table_members("Modality")
        );
        assert_eq!(
            members_of(&schema_for!(Reasoning)),
            table_members("Reasoning")
        );
        assert_eq!(
            members_of(&schema_for!(KbModelFormat)),
            table_members("KbModelFormat")
        );
        assert_eq!(
            members_of(&schema_for!(Commercial)),
            table_members("Commercial")
        );
        assert_eq!(
            members_of(&schema_for!(LicenceBoundary)),
            table_members("LicenceBoundary")
        );
        // `unknown` is Fire's own word for a restriction it cannot read (D-F03-53): no
        // knowledge base writes it, so it is not in the table and not in the signed schema.
        let mut restrictions = members_of(&schema_for!(Restriction));
        restrictions.retain(|word| word != Restriction::Unknown.as_str());
        assert_eq!(restrictions, table_members("Restriction"));
        assert_eq!(
            members_of(&schema_for!(LicenceClass)),
            table_members("LicenceClass")
        );
        assert_eq!(
            members_of(&schema_for!(crate::Intent)),
            table_members("Intent")
        );
        assert_eq!(
            members_of(&schema_for!(FamilyAttention)),
            table_members("FamilyAttention")
        );
        assert_eq!(
            members_of(&schema_for!(LicenceUi)),
            table_members("LicenceUi")
        );
        assert_eq!(
            members_of(&schema_for!(PriorCoefficient)),
            table_members("PriorCoefficient")
        );
        assert_eq!(
            members_of(&schema_for!(MemoryPool)),
            table_members("MemoryPool")
        );
        assert_eq!(
            members_of(&schema_for!(PriorBasis)),
            table_members("PriorBasis")
        );
        assert_eq!(
            members_of(&schema_for!(SpreadKind)),
            table_members("SpreadKind")
        );
        assert_eq!(members_of(&schema_for!(Backend)), table_members("Backend"));
        assert_eq!(
            members_of(&schema_for!(crate::kb::model::QualityBasis)),
            table_members("QualityBasis")
        );
        assert_eq!(
            members_of(&schema_for!(crate::kb::model::QualityBasis)),
            table_members("QualityBasis (basis factors)")
        );
        assert_eq!(
            members_of(&schema_for!(crate::kb::engine::BufferBasis)),
            table_members("BufferBasis")
        );
    }

    #[test]
    fn the_machine_profiles_enumerations_in_the_table_are_the_probes_own() {
        // The fact table of the knowledge base is what its class rules and predicates are written
        // against; the probe is what fills it. A member one side has and the other has not fails
        // here on this side, and against the knowledge base's schema in the drift test (D-F03-45).
        let probed = [
            ("BackendStatus", schema_for!(crate::profile::BackendStatus)),
            (
                "MemoryPressure",
                schema_for!(crate::profile::MemoryPressure),
            ),
            ("ComputeMode", schema_for!(crate::profile::ComputeMode)),
            (
                "MeasurementKind",
                schema_for!(crate::profile::MeasurementKind),
            ),
            (
                "MeasurementUnit",
                schema_for!(crate::profile::MeasurementUnit),
            ),
            ("LibcFamily", schema_for!(crate::profile::LibcFamily)),
            (
                "HypervisorVendor",
                schema_for!(crate::profile::HypervisorVendor),
            ),
            ("CloudProvider", schema_for!(crate::profile::CloudProvider)),
            (
                "ContainerRuntime",
                schema_for!(crate::profile::ContainerRuntime),
            ),
            (
                "ContainerRuntime (installed)",
                schema_for!(crate::profile::ContainerRuntime),
            ),
            ("RuntimeStatus", schema_for!(crate::profile::RuntimeStatus)),
            ("CpuVendor", schema_for!(crate::profile::CpuVendor)),
            ("MemoryKind", schema_for!(crate::profile::MemoryKind)),
            ("GpuKind", schema_for!(crate::profile::GpuKind)),
            ("DriverModel", schema_for!(crate::profile::DriverModel)),
            (
                "DriverPackaging",
                schema_for!(crate::profile::DriverPackaging),
            ),
            (
                "DriverProvider",
                schema_for!(crate::profile::DriverProvider),
            ),
            (
                "UserModeIntegrity",
                schema_for!(crate::profile::UserModeIntegrity),
            ),
            (
                "SmartAppControl",
                schema_for!(crate::profile::SmartAppControl),
            ),
            ("GpuLinkKind", schema_for!(crate::profile::GpuLinkKind)),
            ("StorageMedia", schema_for!(crate::profile::StorageMedia)),
            ("StorageBus", schema_for!(crate::profile::StorageBus)),
            ("StorageRole", schema_for!(crate::profile::StorageRole)),
            ("FormFactor", schema_for!(crate::profile::FormFactor)),
            ("PowerPlan", schema_for!(crate::profile::PowerPlan)),
            ("ThermalState", schema_for!(crate::profile::ThermalState)),
            (
                "PkgManager (package managers)",
                schema_for!(crate::recipe::PkgManager),
            ),
        ];
        for (name, schema) in &probed {
            assert_eq!(members_of(schema), table_members(name), "{name}");
        }
        let tabled = ENUMERATIONS
            .iter()
            .filter(|(name, file, ..)| {
                *file == "machine-profile.schema.json" && !name.starts_with("Row")
            })
            .count();
        assert_eq!(
            tabled,
            probed.len(),
            "every profile enumeration is compared with its type"
        );
    }

    #[test]
    fn the_model_and_policy_shapes_require_what_the_table_says() {
        use crate::kb::model::{
            AttentionGroup, EngineSupport, FamilyArchitecture, Modalities, ModelArchitecture,
            ModelArtifact, ModelContext, ModelHub, ModelLicence, ModelParams,
        };
        use crate::kb::policy::{IntentPolicy, LicenceClassPolicy, RestrictedSpdx};

        let pairs = [
            (required_of(&schema_for!(ModelEntry)), "ModelEntry"),
            (required_of(&schema_for!(ModelHub)), "ModelHub"),
            (required_of(&schema_for!(ModelLicence)), "ModelLicence"),
            (required_of(&schema_for!(Modalities)), "Modalities"),
            (required_of(&schema_for!(ModelParams)), "ModelParams"),
            (required_of(&schema_for!(ModelContext)), "ModelContext"),
            (
                required_of(&schema_for!(ModelArchitecture)),
                "ModelArchitecture",
            ),
            (required_of(&schema_for!(AttentionGroup)), "AttentionGroup"),
            (required_of(&schema_for!(ModelArtifact)), "ModelArtifact"),
            (required_of(&schema_for!(FamilyEntry)), "FamilyEntry"),
            (
                required_of(&schema_for!(FamilyArchitecture)),
                "FamilyArchitecture",
            ),
            (required_of(&schema_for!(EngineSupport)), "EngineSupport"),
            (required_of(&schema_for!(IntentsPolicy)), "IntentsPolicy"),
            (required_of(&schema_for!(IntentPolicy)), "IntentPolicy"),
            (
                required_of(&schema_for!(crate::kb::policy::WorkloadPolicy)),
                "WorkloadPolicy",
            ),
            (
                required_of(&schema_for!(ThresholdsPolicy)),
                "ThresholdsPolicy",
            ),
            (required_of(&schema_for!(LicencesPolicy)), "LicencesPolicy"),
            (
                required_of(&schema_for!(LicenceClassPolicy)),
                "LicenceClassPolicy",
            ),
            (required_of(&schema_for!(RestrictedSpdx)), "RestrictedSpdx"),
            (required_of(&schema_for!(SpeedPrior)), "SpeedPrior"),
            (
                required_of(&schema_for!(crate::kb::priors::NeutralSource)),
                "NeutralSource",
            ),
            (
                required_of(&schema_for!(crate::kb::cards::CardPci)),
                "CardPci",
            ),
            (
                required_of(&schema_for!(crate::kb::policy::FillLabel)),
                "FillLabel",
            ),
            (
                required_of(&schema_for!(crate::kb::engine::BufferTerm)),
                "BufferTerm",
            ),
        ];
        for (generated, name) in pairs {
            assert_eq!(generated, table_required(name), "{name}");
        }
    }

    /// The property names a generated schema states for the shape at its root.
    fn properties_of(schema: &Schema) -> Vec<String> {
        let mut out: Vec<String> = schema
            .as_value()
            .get("properties")
            .and_then(serde_json::Value::as_object)
            .map(|fields| fields.keys().cloned().collect())
            .unwrap_or_default();
        out.sort();
        out
    }

    #[test]
    fn the_optional_properties_in_the_table_are_the_types_own() {
        // The same other half as for the enumerations and the required lists: a field added to
        // the type and not to the table would be read by this crate and checked by nobody, and a
        // name in the table that the type does not carry would be checked and read by nobody.
        use crate::kb::engine::{BufferTerm, EngineEntry};
        use crate::kb::policy::Headroom;

        let table = |name: &str| -> Vec<String> {
            PROPERTIES
                .iter()
                .find(|(shape, ..)| *shape == name)
                .map_or_else(
                    || panic!("{name} is not in the table"),
                    |(.., values)| sorted(values),
                )
        };
        assert_eq!(properties_of(&schema_for!(Headroom)), table("Headroom"));
        assert_eq!(
            properties_of(&schema_for!(crate::kb::policy::WorkloadPolicy)),
            table("WorkloadPolicy")
        );
        assert_eq!(
            properties_of(&schema_for!(crate::kb::policy::QualityPolicy)),
            table("QualityPolicy")
        );
        // A pin: every field the type names, and `extra` for what it does not.
        assert_eq!(
            properties_of(&schema_for!(crate::kb::index::ArtifactPin)),
            table("ArtifactPin")
        );
        // None of them is required, which is why a `required` list cannot stand in for this.
        assert_eq!(required_of(&schema_for!(Headroom)).len(), 0);

        // An engine's buffers: every field of a term, and the three keys of the article this
        // crate reads. The article has many more, which are the knowledge base's and are not listed.
        assert_eq!(properties_of(&schema_for!(BufferTerm)), table("BufferTerm"));
        assert_eq!(
            properties_of(&schema_for!(EngineEntry)),
            table("EngineEntry (what the planner reads)")
        );

        // A prior's every member, the card row's four and its figure, and the thresholds' members
        // (spec F03, D-F03-48, D-F03-49; F06, D-F06-94).
        assert_eq!(
            properties_of(&schema_for!(SpeedPrior)),
            table("SpeedPrior (every member read)")
        );
        assert_eq!(
            properties_of(&schema_for!(crate::kb::cards::CardRow)),
            table("CardRow (what the lookup reads)")
        );
        assert_eq!(
            properties_of(&schema_for!(ThresholdsPolicy)),
            table("ThresholdsPolicy (what the planner reads)")
        );
    }
}
