// SPDX-License-Identifier: Apache-2.0
//! The knowledge base's shapes: the signed manifest, the channel pointer, the fourteen compiled
//! indices, the predicate grammar, the class rules and the download host allowlist (spec F03).
//!
//! These types are the contract between `ever-co/fire` and `ever-co/fire-kb`. The knowledge base's
//! compiler produces exactly them; `fire-kb` accepts exactly them and nothing else. From this
//! milestone on the Rust types are the source of truth and the other repository's JSON Schemas are
//! generated from them (spec F03, D-F03-21), with a drift test that compares the two (D-F03-24).
//!
//! Nothing here is behaviour: no file is read, no hash computed, no signature verified. That is
//! `fire-kb`'s, which is the trust boundary.

pub mod article;
pub mod bench;
pub mod candidate;
pub mod cards;
pub mod classes;
pub mod engine;
pub mod hosts;
pub mod index;
pub mod latest;
pub mod manifest;
pub mod model;
pub mod policy;
pub mod predicate;
pub mod priors;
pub mod schema;
mod schema_candidates;
mod schema_recipes;
pub mod state;
pub mod time;
pub mod vocab;

pub use article::{ArticleMeta, FixSignal, Section, SourceRef};
pub use bench::{
    BenchInputs, BenchProfile, BenchTest, EstimateLevel, PRIOR_ID_PATTERN, PromptSizing,
    RESULT_SCHEMA, ResultRow, RowCoefficientPriors, RowCoefficients, RowConditions, RowCpu,
    RowEngine, RowEstimate, RowGpu, RowHardware, RowHub, RowMeasurement, RowMemory, RowMemoryType,
    RowModel, RowOs, RowPlacement, RowProcess, RowSource, RowStorage, RowStorageBus, TestKind,
};
pub use candidate::{
    CANDIDATES_SCHEMA_1, CandidateArch, CandidateBuild, CandidateLicence, CandidateLine,
    CandidatesArchive, CandidatesBlock, Gated, LicenceBy,
};
pub use cards::{CardPci, CardRow, GibRange};
pub use classes::{
    BestDeviceRules, ClassRules, FamilyRule, MemoryValue, MinusMax, PreferRule, RankBy, RankOrder,
    TagRule, TierRule, UsableMemoryRule,
};
pub use engine::{BufferBasis, BufferTerm, DraftingStatement, EngineEntry};
pub use hosts::{HostEntry, HostPolicy};
pub use index::{
    AdapterEntry, AdaptersIndex, ArticleEntry, ArticlesIndex, ArtifactEntry, ArtifactPin,
    ArtifactsIndex, BenchIndex, BrainsIndex, ClassesIndex, ExactResult, IndexEnvelope, ModelsIndex,
    PinMedia, PolicyIndex, PromptEntry, PromptsIndex, ProvidersIndex, RecipeEntry,
    RecipeVariantFacts, RecipesIndex, ResultsIndex, ScanIndex, ServiceEntry, ServicesIndex,
    VariantDownload,
};
pub use latest::LatestPointer;
pub use manifest::{
    ArtifactsIndexRef, BundleArchive, BundleFile, BundleManifest, HexError, KeyIdHex, ManifestKeys,
    ManifestSignatures, ManifestSource, Sha256Hex,
};
pub use model::{
    ArtifactTrust, AttentionGroup, AttentionKind, Capabilities, Commercial, EngineSupport,
    FamilyArchitecture, FamilyAttention, FamilyEntry, KbModelFormat, LicenceBoundary, LicenceClass,
    Modalities, Modality, ModelArchitecture, ModelArtifact, ModelContext, ModelEntry, ModelHub,
    ModelLicence, ModelParams, ModelPart, QualityBasis, QualityEntry, Reasoning, Restriction,
    Serving, SizeClass, UnreadPart, WorkingSetTerm,
};
pub use policy::{
    FillLabel, Headroom, IntentPolicy, IntentWeights, IntentsPolicy, LicenceClassPolicy, LicenceUi,
    LicencesPolicy, MetricKind, QualityPolicy, ResidencyPolicy, ResidencyRule, RestrictedSpdx,
    SlotPolicy, ThresholdsPolicy, TuningThresholds, UnreadRow, WorkloadPolicy,
};
pub use predicate::{
    Computed, FactPath, FactPathError, NumberOrComputed, Operator, Predicate, Scalar,
    ScalarOrComputed, Term,
};
pub use priors::{
    Backend, MemoryPool, NeutralSource, PriorBasis, PriorCoefficient, SpeedPrior, Spread,
    SpreadKind,
};
pub use state::{ChannelTrust, CurrentRelease, TrustRecord};
pub use time::{KbDate, KbTimestamp, KbTimestampError};
pub use vocab::{
    Arch, ArticleStatus, ArticleType, ConsentFlag, HostRole, INDEX_NAMES, IndexName, KB_SCHEMA_1,
    LATEST_SCHEMA_1, OsFamily, PinKind, SignaturePolicy, SignerRole, Slot, SupplyChain, Tier,
    TrustLevel,
};

/// The schema majors of the knowledge base this build of Fire reads (spec F03, D-F03-2).
///
/// Fire asks a channel for the newest major it supports and falls back to the next lower one when
/// that channel publishes none. A bundle outside this list is refused before any signature work.
pub const SUPPORTED_SCHEMA_MAJORS: [u32; 1] = [1];

/// The schema string of the newest major this build reads.
pub const KB_SCHEMA: &str = KB_SCHEMA_1;

/// The schema string a bundle of `major` carries.
pub fn schema_of_major(major: u32) -> String {
    format!("ever-fire/kb@{major}")
}

/// The archive's asset name for a channel, major and release.
pub fn bundle_name(major: u32, channel: crate::Channel, release: u64) -> String {
    format!("kb-{major}-{}-{release}.tar.zst", channel.as_str())
}

/// The release tag the assets of one release live under.
pub fn release_tag(major: u32, channel: crate::Channel, release: u64) -> String {
    format!("kb-{major}-{}-{release}", channel.as_str())
}

/// The rolling release tag that carries a channel's `latest.json`.
pub fn channel_tag(major: u32, channel: crate::Channel) -> String {
    format!("kb-{major}-{}", channel.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Channel;

    #[test]
    fn the_asset_names_are_the_ones_the_knowledge_base_publishes() {
        assert_eq!(bundle_name(1, Channel::Edge, 7), "kb-1-edge-7.tar.zst");
        assert_eq!(release_tag(1, Channel::Stable, 412), "kb-1-stable-412");
        assert_eq!(channel_tag(1, Channel::Beta), "kb-1-beta");
        assert_eq!(schema_of_major(1), KB_SCHEMA);
        assert_eq!(KB_SCHEMA, "ever-fire/kb@1");
        assert_eq!(SUPPORTED_SCHEMA_MAJORS, [1]);
    }
}
