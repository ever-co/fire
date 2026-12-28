// SPDX-License-Identifier: Apache-2.0
//! The knowledge base's shared vocabulary (spec F03, D-F03-21).
//!
//! These are the closed enumerations of `ever-fire/kb@1`. An unknown value is an error on read,
//! as everywhere else in this crate: a silent fallback could turn an unknown safety class, an
//! unknown supply-chain level or an unknown host role into a weaker one.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The schema string every compiled index and every manifest of major 1 carries.
pub const KB_SCHEMA_1: &str = "ever-fire/kb@1";

/// The schema string of the channel pointer of major 1.
pub const LATEST_SCHEMA_1: &str = "ever-fire/latest@1";

/// What an article is about.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ArticleType {
    /// An inference engine.
    Engine,
    /// A shared prerequisite several engines need.
    Runtime,
    /// A GPU driver on one operating system.
    Driver,
    /// A hardware class family.
    Class,
    /// A family of models.
    Family,
    /// One model entry.
    Model,
    /// A decision guide.
    Guide,
    /// A tuning guide.
    Tuning,
    /// A troubleshooting article.
    Fix,
    /// A generated summary of measured results.
    Result,
    /// A setup brain.
    Brain,
    /// A cloud provider.
    Provider,
}

impl ArticleType {
    /// The type as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Engine => "engine",
            Self::Runtime => "runtime",
            Self::Driver => "driver",
            Self::Class => "class",
            Self::Family => "family",
            Self::Model => "model",
            Self::Guide => "guide",
            Self::Tuning => "tuning",
            Self::Fix => "fix",
            Self::Result => "result",
            Self::Brain => "brain",
            Self::Provider => "provider",
        }
    }
}

impl fmt::Display for ArticleType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A modality slot a model or an engine serves.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    /// Text generation.
    Text,
    /// Embeddings.
    Embeddings,
    /// Reranking.
    Rerank,
    /// Speech to text.
    Stt,
    /// Text to speech.
    Tts,
    /// Images.
    Image,
    /// Video.
    Video,
    /// Realtime audio.
    Realtime,
}

impl Slot {
    /// The slot as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Embeddings => "embeddings",
            Self::Rerank => "rerank",
            Self::Stt => "stt",
            Self::Tts => "tts",
            Self::Image => "image",
            Self::Video => "video",
            Self::Realtime => "realtime",
        }
    }
}

impl fmt::Display for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether an article still describes something Fire should offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArticleStatus {
    /// Offered.
    Active,
    /// Offered, but marked as not yet proven.
    Experimental,
    /// Still resolvable, no longer offered.
    Deprecated,
    /// Replaced by the article named in `superseded_by`.
    Superseded,
}

impl ArticleStatus {
    /// The status as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Experimental => "experimental",
            Self::Deprecated => "deprecated",
            Self::Superseded => "superseded",
        }
    }

    /// Whether an article with this status may enter a candidate set (spec F03, D-F03-32).
    pub const fn is_offered(self) -> bool {
        matches!(self, Self::Active | Self::Experimental)
    }
}

/// Something the user must agree to before a variant may run.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ConsentFlag {
    /// A licence has to be accepted before the download.
    Licence,
    /// The download is larger than the knowledge base's threshold.
    LargeDownload,
    /// Anything is downloaded at all, which may cost on a metered connection.
    MeteredNetwork,
    /// The licence restricts what the result may be used for.
    RestrictedLicence,
    /// The model has not been run by the project: a build of the knowledge base's candidates,
    /// which a person asked for, by naming it or by picking it on the review. Fire asks for it
    /// itself, and no policy gives it.
    UntestedModel,
}

impl ConsentFlag {
    /// The flag as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Licence => "licence",
            Self::LargeDownload => "large_download",
            Self::MeteredNetwork => "metered_network",
            Self::RestrictedLicence => "restricted_licence",
            Self::UntestedModel => "untested_model",
        }
    }
}

/// An operating system family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OsFamily {
    /// Windows.
    Windows,
    /// Linux.
    Linux,
    /// macOS.
    Macos,
}

impl OsFamily {
    /// The family as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::Macos => "macos",
        }
    }
}

/// A processor architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Arch {
    /// 64-bit x86.
    X86_64,
    /// 64-bit ARM.
    Arm64,
}

impl Arch {
    /// The architecture as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Arm64 => "arm64",
        }
    }
}

/// How large a machine is, inside its family.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Smallest.
    Xs,
    /// Small.
    S,
    /// Medium.
    M,
    /// Large.
    L,
    /// Larger.
    Xl,
    /// Largest.
    Xxl,
}

impl Tier {
    /// The tier as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Xs => "xs",
            Self::S => "s",
            Self::M => "m",
            Self::L => "l",
            Self::Xl => "xl",
            Self::Xxl => "xxl",
        }
    }
}

impl fmt::Display for Tier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a downloadable thing is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PinKind {
    /// An engine archive.
    EngineArchive,
    /// A runtime archive.
    RuntimeArchive,
    /// A driver installer.
    DriverInstaller,
    /// A model file.
    ModelFile,
    /// A hash-locked list of Python wheels.
    PythonLock,
    /// A container image, pinned by digest.
    ContainerImage,
    /// A tool an engine needs.
    Tool,
    /// An input for a benchmark profile.
    BenchInput,
    /// A package repository's signing key.
    RepoKey,
}

impl PinKind {
    /// The kind as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EngineArchive => "engine-archive",
            Self::RuntimeArchive => "runtime-archive",
            Self::DriverInstaller => "driver-installer",
            Self::ModelFile => "model-file",
            Self::PythonLock => "python-lock",
            Self::ContainerImage => "container-image",
            Self::Tool => "tool",
            Self::BenchInput => "bench-input",
            Self::RepoKey => "repo-key",
        }
    }
}

/// How well an artifact's origin is pinned. Fire refuses anything weaker than these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SupplyChain {
    /// A signed release feed.
    SignedFeed,
    /// An archive with a published hash.
    HashedArchive,
    /// Wheels locked by hash.
    LockedWheels,
    /// A container image by digest.
    ImageDigest,
}

impl SupplyChain {
    /// The level as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SignedFeed => "signed-feed",
            Self::HashedArchive => "hashed-archive",
            Self::LockedWheels => "locked-wheels",
            Self::ImageDigest => "image-digest",
        }
    }
}

/// What a host on the download allowlist may be used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HostRole {
    /// An artifact pin's URL may name it.
    Download,
    /// Only reachable through a redirect from a download host.
    Redirect,
    /// Container images, by digest.
    Registry,
}

impl HostRole {
    /// The role as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Download => "download",
            Self::Redirect => "redirect",
            Self::Registry => "registry",
        }
    }
}

/// Which signatures a channel's releases need (spec F03, D-F03-5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum SignaturePolicy {
    /// One development signature, or both a maintainer and the CI key. `edge` only.
    #[serde(rename = "dev-or-maintainer-and-ci")]
    DevOrMaintainerAndCi,
    /// Both a maintainer and the CI key.
    #[serde(rename = "maintainer-and-ci")]
    MaintainerAndCi,
}

impl SignaturePolicy {
    /// The policy as written in the manifest.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DevOrMaintainerAndCi => "dev-or-maintainer-and-ci",
            Self::MaintainerAndCi => "maintainer-and-ci",
        }
    }

    /// The policy a channel's releases are compiled and verified under.
    pub const fn for_channel(channel: crate::Channel) -> Self {
        match channel {
            crate::Channel::Edge => Self::DevOrMaintainerAndCi,
            crate::Channel::Beta | crate::Channel::Stable => Self::MaintainerAndCi,
        }
    }
}

/// Who a signing key belongs to. The role comes from Fire's key configuration, never from a
/// signature (spec F03, D-F03-3).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SignerRole {
    /// A development key. Accepted on `edge` only, explicitly, never as a fallback.
    Dev,
    /// A maintainer's key.
    Maintainer,
    /// The knowledge base's CI key.
    Ci,
}

impl SignerRole {
    /// The role as written in a key file name and a trusted comment.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Maintainer => "maintainer",
            Self::Ci => "ci",
        }
    }

    /// The role a key file name begins with, if it is one.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "dev" => Some(Self::Dev),
            "maintainer" => Some(Self::Maintainer),
            "ci" => Some(Self::Ci),
            _ => None,
        }
    }
}

impl fmt::Display for SignerRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a release's signatures were trusted (spec F03, D-F03-13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrustLevel {
    /// Against the keys compiled into this build of Fire. The only level a real release reaches.
    BuiltIn,
    /// Against keys a developer pointed Fire at for one local directory.
    Development,
}

impl TrustLevel {
    /// The level as it is written in `kb/current.json` and shown by `fire kb status`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BuiltIn => "built_in",
            Self::Development => "development",
        }
    }

    /// Whether an acceptance at this level may raise the channel's anti-rollback floor.
    pub const fn raises_the_floor(self) -> bool {
        matches!(self, Self::BuiltIn)
    }
}

/// One of the fourteen compiled index files of a bundle (spec F03, §3.5).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum IndexName {
    /// Every article's frontmatter and its sections.
    Articles,
    /// Every validated recipe with its computed safety facts.
    Recipes,
    /// Model families and model entries.
    Models,
    /// Every artifact pin.
    Artifacts,
    /// The class rules and the class articles.
    Classes,
    /// Intents, residency, licences, thresholds and the download hosts.
    Policy,
    /// Service definitions per engine.
    Services,
    /// Protocol adapters per engine.
    Adapters,
    /// Benchmark profiles.
    Bench,
    /// Where other tools keep models.
    Scan,
    /// Cloud provider capabilities.
    Providers,
    /// The setup brain catalogue.
    Brains,
    /// Agent prompts, questions and reasons.
    Prompts,
    /// Aggregates over the measured results.
    Results,
}

/// Every index file a bundle must hold, in the order the bundle lists them.
pub const INDEX_NAMES: [IndexName; 14] = [
    IndexName::Adapters,
    IndexName::Articles,
    IndexName::Artifacts,
    IndexName::Bench,
    IndexName::Brains,
    IndexName::Classes,
    IndexName::Models,
    IndexName::Policy,
    IndexName::Prompts,
    IndexName::Providers,
    IndexName::Recipes,
    IndexName::Results,
    IndexName::Scan,
    IndexName::Services,
];

impl IndexName {
    /// The name as written in the envelope and in the file name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Articles => "articles",
            Self::Recipes => "recipes",
            Self::Models => "models",
            Self::Artifacts => "artifacts",
            Self::Classes => "classes",
            Self::Policy => "policy",
            Self::Services => "services",
            Self::Adapters => "adapters",
            Self::Bench => "bench",
            Self::Scan => "scan",
            Self::Providers => "providers",
            Self::Brains => "brains",
            Self::Prompts => "prompts",
            Self::Results => "results",
        }
    }

    /// The file's path inside the bundle.
    pub fn bundle_path(self) -> String {
        format!("index/{}.json", self.as_str())
    }
}

impl fmt::Display for IndexName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text<T: Serialize>(value: T) -> String {
        serde_json::to_value(value)
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn values_are_written_the_way_the_knowledge_base_writes_them() {
        assert_eq!(text(ArticleType::Engine), "engine");
        assert_eq!(text(Slot::Embeddings), "embeddings");
        assert_eq!(text(ArticleStatus::Superseded), "superseded");
        assert_eq!(text(ConsentFlag::LargeDownload), "large_download");
        assert_eq!(text(OsFamily::Macos), "macos");
        assert_eq!(text(Arch::X86_64), "x86_64");
        assert_eq!(text(Tier::Xxl), "xxl");
        assert_eq!(text(PinKind::ContainerImage), "container-image");
        assert_eq!(text(SupplyChain::HashedArchive), "hashed-archive");
        assert_eq!(text(HostRole::Redirect), "redirect");
        assert_eq!(text(SignerRole::Maintainer), "maintainer");
        assert_eq!(text(IndexName::Articles), "articles");
        assert_eq!(
            text(SignaturePolicy::DevOrMaintainerAndCi),
            "dev-or-maintainer-and-ci"
        );
    }

    #[test]
    fn as_str_matches_the_serialised_form() {
        for value in [ArticleType::Engine, ArticleType::Provider, ArticleType::Fix] {
            assert_eq!(text(value), value.as_str());
        }
        for value in [Slot::Text, Slot::Realtime] {
            assert_eq!(text(value), value.as_str());
        }
        for value in [PinKind::RepoKey, PinKind::PythonLock] {
            assert_eq!(text(value), value.as_str());
        }
        assert_eq!(text(HostRole::Download), HostRole::Download.as_str());
        assert_eq!(
            text(SignaturePolicy::MaintainerAndCi),
            SignaturePolicy::MaintainerAndCi.as_str()
        );
        for name in INDEX_NAMES {
            assert_eq!(text(name), name.as_str());
        }
    }

    #[test]
    fn the_policy_table_is_the_one_in_the_spec() {
        assert_eq!(
            SignaturePolicy::for_channel(crate::Channel::Edge),
            SignaturePolicy::DevOrMaintainerAndCi
        );
        assert_eq!(
            SignaturePolicy::for_channel(crate::Channel::Beta),
            SignaturePolicy::MaintainerAndCi
        );
        assert_eq!(
            SignaturePolicy::for_channel(crate::Channel::Stable),
            SignaturePolicy::MaintainerAndCi
        );
    }

    #[test]
    fn every_index_is_named_once_and_has_a_bundle_path() {
        let mut names: Vec<&str> = INDEX_NAMES.iter().map(|n| n.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 14);
        assert_eq!(IndexName::Policy.bundle_path(), "index/policy.json");
    }

    #[test]
    fn an_unknown_value_is_refused() {
        assert!(serde_json::from_value::<ArticleType>(json!("recipe")).is_err());
        assert!(serde_json::from_value::<SupplyChain>(json!("moving-branch")).is_err());
        assert!(serde_json::from_value::<SignerRole>(json!("owner")).is_err());
        assert!(serde_json::from_value::<HostRole>(json!("mirror")).is_err());
    }

    #[test]
    fn only_offered_statuses_enter_a_candidate_set() {
        assert!(ArticleStatus::Active.is_offered());
        assert!(ArticleStatus::Experimental.is_offered());
        assert!(!ArticleStatus::Deprecated.is_offered());
        assert!(!ArticleStatus::Superseded.is_offered());
    }
}
