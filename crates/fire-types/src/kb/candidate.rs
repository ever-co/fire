// SPDX-License-Identifier: Apache-2.0
//! The unverified tier of the knowledge base: model candidates nobody has run (spec F03, §12.4;
//! spec F01, §8; the knowledge base's K13).
//!
//! A release may name, in its signed manifest, an archive beside its bundle that holds one line
//! of JSON per hub repository: the repository at one commit, with the single-file builds found
//! in it and the licence its uploader tagged. The knowledge base's own generator wrote the
//! lines from the model hub's public record; it proved that each file exists there at that
//! commit with that size and digest, and nothing else. No line is in an index, none has an id,
//! and nothing in a release can refer to one.
//!
//! The word: a **candidate** in this module is a line of that tier. It is not the candidate of
//! a ranking ([`crate::Candidate`]): each build of a line becomes one of those only when a
//! person asks for it (spec F09, D-F09-142).
//!
//! `candidate.schema.json` and the `candidates` block of `manifest.schema.json` in
//! `ever-co/fire-kb/schema/1/` are the contract. A line is **closed**: one with a member this
//! Fire does not know is not read, because a member added to a build is not one a reader may
//! pass over. Nothing here is behaviour: no archive is fetched and no hash compared.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::kb::manifest::Sha256Hex;
use crate::kb::model::{Commercial, KbModelFormat, LicenceClass, Restriction};
use crate::kb::time::KbDate;
use crate::kb::vocab::Slot;

/// The schema string of the tier this build reads.
pub const CANDIDATES_SCHEMA_1: &str = "ever-fire/candidates@1";

/// The three places an address form names, each exactly once.
pub const URL_PLACES: [&str; 3] = ["{repo}", "{revision}", "{file}"];

/// A hub repository, `owner/name`, as the schema writes it.
pub const REPO_PATTERN: &str = "^[A-Za-z0-9][-A-Za-z0-9._]*/[A-Za-z0-9][-A-Za-z0-9._]*$";
/// A full commit id.
pub const REVISION_PATTERN: &str = "^[0-9a-f]{40}$";
/// A file's path in its repository.
pub const FILE_PATTERN: &str = "^[A-Za-z0-9][-A-Za-z0-9._/]*$";
/// A quantisation label.
pub const QUANT_PATTERN: &str = "^[A-Za-z0-9_.-]+$";
/// A licence tag of the hub.
pub const LICENCE_TAG_PATTERN: &str = "^[a-z0-9][a-z0-9.+_-]*$";
/// An archive's name beside the bundle.
pub const ARCHIVE_NAME_PATTERN: &str =
    "^kb-[0-9]+-(edge|beta|stable)-[0-9]+-candidates(-folders)?(-[0-9a-f]{2})?\\.tar\\.zst$";

/// The most files a folder build states (the knowledge base's K17, D-K17-2).
pub const FOLDER_FILES_MAX: usize = 512;
/// The longest a path inside a folder may be, in characters (`folder_path`).
pub const FOLDER_PATH_MAX: usize = 256;

/// The manifest's `candidates` block: where the tier of a release is, and what it holds.
///
/// It is signed with the rest of the manifest, so an archive is checked against it before it is
/// opened, exactly as a pin is. Closed, as the knowledge base's schema closes it (spec F01,
/// D-F01-59): a member this Fire does not know costs the tier, and the manifest keeps it as
/// written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CandidatesBlock {
    /// The schema of the tier: [`CANDIDATES_SCHEMA_1`].
    pub schema: String,
    /// The day the newest listing was read from the hub.
    pub read: KbDate,
    /// How many candidates the archives hold.
    pub count: u64,
    /// How many builds they name.
    pub builds: u64,
    /// The address of a build, with `{repo}`, `{revision}` and `{file}` each once. Its host is
    /// among the manifest's hosts.
    pub url: String,
    /// What a reader says of every licence in the tier, word for word. Absent in a release
    /// from before the sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<String>,
    /// The archives, each holding the shards `from` to `to`.
    pub archives: Vec<CandidatesArchive>,
}

impl CandidatesBlock {
    /// The address of one build: the form with its three places filled.
    ///
    /// `None`: the form does not name each place exactly once, so no address can be made from
    /// it that says which file it is of. The parts are written in as they are; a caller hands
    /// in parts of a line that passed [`CandidateLine::check`].
    pub fn address(&self, repo: &str, revision: &str, file: &str) -> Option<String> {
        if URL_PLACES
            .iter()
            .any(|place| self.url.matches(place).count() != 1)
        {
            return None;
        }
        Some(
            self.url
                .replace("{repo}", repo)
                .replace("{revision}", revision)
                .replace("{file}", file),
        )
    }

    /// The repository's own page: the form up to and with `{repo}`, filled. It is where the
    /// licence text is; the tier carries none.
    pub fn page(&self, repo: &str) -> Option<String> {
        let (before, _) = self.url.split_once("{repo}")?;
        (self.url.matches("{repo}").count() == 1).then(|| format!("{before}{repo}"))
    }
}

/// One archive of the tier, in the bundle's own format.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CandidatesArchive {
    /// The asset's name beside the bundle.
    pub name: String,
    /// The archive's SHA-256.
    pub sha256: Sha256Hex,
    /// The archive's size in bytes.
    pub bytes: u64,
    /// The sum of the unpacked shards' sizes.
    pub unpacked_bytes: u64,
    /// The first shard it holds, two hexadecimal digits.
    pub from: String,
    /// The last shard it holds, two hexadecimal digits.
    pub to: String,
    /// What its lines are (spec F03, D-F03-62; the knowledge base's K17, R-K17-5): single-file
    /// builds in `candidates/hub/<xx>.jsonl`, or folder builds in
    /// `candidates/folders/<xx>.jsonl`. Absent: single files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ArchiveKind>,
}

/// What the lines of an archive of the tier are (spec F03, D-F03-62).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveKind {
    /// Lines whose builds are single files: `candidates/hub/<xx>.jsonl`.
    File,
    /// Lines whose build is a folder: `candidates/folders/<xx>.jsonl`.
    Folder,
}

impl ArchiveKind {
    /// The word as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Folder => "folder",
        }
    }

    /// The folder of the archive that holds its shards.
    pub const fn shards(self) -> &'static str {
        match self {
            Self::File => "hub",
            Self::Folder => "folders",
        }
    }
}

impl CandidatesArchive {
    /// What its lines are: `file` where the manifest says nothing.
    pub fn kind(&self) -> ArchiveKind {
        self.kind.unwrap_or(ArchiveKind::File)
    }

    /// Whether the shard `<xx>` is one this archive holds. A shard that is not two lower-case
    /// hexadecimal digits is in no archive.
    pub fn holds(&self, shard: &str) -> bool {
        is_shard(shard)
            && is_shard(&self.from)
            && is_shard(&self.to)
            && self.from.as_str() <= shard
            && shard <= self.to.as_str()
    }
}

/// Whether `text` is a shard's name: two lower-case hexadecimal digits.
pub fn is_shard(text: &str) -> bool {
    text.len() == 2
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// One line of `candidates/hub/<xx>.jsonl`: one hub repository at one commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CandidateLine {
    /// The hub repository, `owner/name`, in the hub's own spelling.
    pub repo: String,
    /// The full commit id the repository's files were read at.
    pub revision: String,
    /// The slot the model serves.
    pub slot: Slot,
    /// The licence its uploader tagged, and what the knowledge base's table makes of it.
    pub licence: CandidateLicence,
    /// Whether, and how, the hub gates the repository.
    pub gated: Gated,
    /// A coarse order for a list, 0 to 9: how often it was downloaded, on a logarithmic scale,
    /// on the day the listing was read. Never a score of quality.
    pub popularity: u8,
    /// The builds, best label first, one per label.
    pub builds: Vec<CandidateBuild>,
    /// The repository this one says it was made from, when it names exactly one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The curated model entry whose repository is `base`, or is `repo` itself. Exact or
    /// absent: its layers, parameter split and family then apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub like: Option<String>,
    /// The architecture name the file's own metadata declares, as the hub reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
    /// The parameter count the hub reports from the file's metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<u64>,
    /// The native context, in tokens, the file's metadata declares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// Layer facts from the base model's published configuration. Reserved by the schema: the
    /// first generator writes none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<CandidateArch>,
}

impl CandidateLine {
    /// Whether the line may be used: its words are of the form the schema states.
    ///
    /// An address is made from `repo`, `revision` and a build's `file`, and a release is data,
    /// not a promise: each is held to its form here before it names anything. Beyond the
    /// schema's patterns, no part of a path may be `.` or `..` or empty, so an address never
    /// leaves the repository it names.
    ///
    /// # Errors
    ///
    /// What is wrong, in a sentence that names the member.
    pub fn check(&self) -> Result<(), String> {
        // The restriction is the class's own word, and `none` exactly for a permissive class:
        // a line that says otherwise says two things, and is read as neither.
        let licence = &self.licence;
        let class = serde_json::to_value(licence.class).unwrap_or_default();
        let restricted = serde_json::to_value(licence.restricted).unwrap_or_default();
        let agrees = if licence.class == LicenceClass::Permissive {
            licence.restricted == Restriction::None
        } else {
            class == restricted
        };
        if !agrees {
            return Err(format!(
                "the licence's class is {class} and what it restricts is {restricted}, which \
                 disagree"
            ));
        }
        if !is_repo(&self.repo) {
            return Err("`repo` is not `owner/name` in the form the schema states".to_owned());
        }
        if !is_revision(&self.revision) {
            return Err("`revision` is not a full commit id".to_owned());
        }
        if let Some(base) = &self.base
            && !is_repo(base)
        {
            return Err("`base` is not `owner/name` in the form the schema states".to_owned());
        }
        if self.popularity > 9 {
            return Err("`popularity` is above 9".to_owned());
        }
        if self.builds.is_empty() || self.builds.len() > 64 {
            return Err("`builds` holds none, or more than 64".to_owned());
        }
        if !is_tag(&self.licence.tag) || self.licence.name.as_deref().is_some_and(|n| !is_tag(n)) {
            return Err("the licence's `tag` or `name` is not a tag of the hub".to_owned());
        }
        self.check_kinds()?;
        for (at, build) in self.builds.iter().enumerate() {
            if !is_file(&build.file) {
                return Err(format!(
                    "the `file` of build {} is not a path inside the repository",
                    at + 1
                ));
            }
            if build.quant.is_empty() || build.quant.len() > 32 || !build.quant.bytes().all(quant) {
                return Err(format!("the `quant` of build {} is not a label", at + 1));
            }
            if build.bytes == 0 {
                return Err(format!("build {} states a size of nought", at + 1));
            }
            if self.builds[..at]
                .iter()
                .any(|before| before.quant.eq_ignore_ascii_case(&build.quant))
            {
                return Err(format!("two builds carry the label `{}`", build.quant));
            }
        }
        Ok(())
    }

    /// The words the tier may write for a slot and a format, and the rules of a folder (spec
    /// F01, D-F01-61; the knowledge base's K17): `text` or `embeddings`, and `embeddings` only
    /// of `safetensors`; `gguf` a single file, `safetensors` and `mlx` always a folder; a line
    /// with a folder has that one build; every folder held to [`CandidateBuild::check_folder`].
    fn check_kinds(&self) -> Result<(), String> {
        if !matches!(self.slot, Slot::Text | Slot::Embeddings) {
            return Err(format!(
                "`slot` is `{}`, which the tier does not write",
                self.slot.as_str()
            ));
        }
        for (at, build) in self.builds.iter().enumerate() {
            let folder_format = match build.format {
                KbModelFormat::Gguf => false,
                KbModelFormat::Safetensors | KbModelFormat::Mlx => true,
                other => {
                    return Err(format!(
                        "build {} is of the format `{}`, which the tier does not write",
                        at + 1,
                        other.as_str()
                    ));
                }
            };
            if folder_format == build.folder.is_empty() {
                return Err(format!(
                    "build {} is of the format `{}` and {} `folder`",
                    at + 1,
                    build.format.as_str(),
                    if folder_format {
                        "states no"
                    } else {
                        "states a"
                    }
                ));
            }
            if self.slot == Slot::Embeddings && build.format != KbModelFormat::Safetensors {
                return Err(format!(
                    "build {} of an `embeddings` line is not of the format `safetensors`",
                    at + 1
                ));
            }
            build
                .check_folder()
                .map_err(|why| format!("the folder of build {}: {why}", at + 1))?;
        }
        if self.builds.len() > 1 && self.builds.iter().any(CandidateBuild::is_folder) {
            return Err("a line with a folder build has more than that one build".to_owned());
        }
        Ok(())
    }

    /// The build with this label, without regard to letter case.
    pub fn build(&self, quant: &str) -> Option<&CandidateBuild> {
        self.builds
            .iter()
            .find(|build| build.quant.eq_ignore_ascii_case(quant))
    }

    /// The shard this line belongs in: the first byte, in hexadecimal, of the SHA-256 of
    /// `repo` in lower case. The digest is the caller's: this crate computes none.
    pub fn shard_of_digest(repo_sha256: &Sha256Hex) -> &str {
        &repo_sha256.as_str()[..2]
    }
}

/// One build of a candidate: a single file that holds tensors and no code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CandidateBuild {
    /// The file's format.
    pub format: KbModelFormat,
    /// The quantisation label the file's name states: its uploader's claim.
    pub quant: String,
    /// The file's path in the repository.
    pub file: String,
    /// The file's size, as the hub publishes it.
    pub bytes: u64,
    /// The file's SHA-256, as the hub's large-file record publishes it.
    pub sha256: Sha256Hex,
    /// The build is a folder: every file of it, in the paths' byte order, each with its size
    /// and SHA-256, the build's own `file` among them exactly once with the same size and
    /// digest (spec F01, D-F01-61; the knowledge base's K17, D-K17-2). Empty: one file — which
    /// the tier says by leaving `folder` out: a stated `folder: []` is no line of the schema, and
    /// does not read.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "stated_folder"
    )]
    pub folder: Vec<CandidateFolderFile>,
}

/// A build's `folder` as the tier states it: present, it lists files. The schema holds it to 2
/// to 512 of them and refuses `folder: []` (the knowledge base's K17, D-K17-2); a line that
/// states one is not read, as any line its schema refuses, and costs that line only.
fn stated_folder<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<CandidateFolderFile>, D::Error> {
    let files = Vec::<CandidateFolderFile>::deserialize(deserializer)?;
    if files.is_empty() {
        return Err(serde::de::Error::custom(
            "`folder` is stated with no file: a folder lists 2 to 512",
        ));
    }
    Ok(files)
}

/// One file of a folder build, as the tier states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CandidateFolderFile {
    /// Where it lies in the folder, relative to it: the form `folder_path` states.
    pub path: String,
    /// Its size.
    pub bytes: u64,
    /// Its SHA-256.
    pub sha256: Sha256Hex,
}

impl CandidateBuild {
    /// Whether the build is a folder.
    pub fn is_folder(&self) -> bool {
        !self.folder.is_empty()
    }

    /// A folder's rules, as the knowledge base's schema and the store state them: 2 to 512
    /// files, each path of the form `folder_path` and at most 256 characters, in the paths'
    /// byte order with none twice, and the build's own `file` among them exactly once, with the
    /// same size and digest. One file has no folder to hold.
    ///
    /// # Errors
    ///
    /// What is wrong, in a sentence.
    pub fn check_folder(&self) -> Result<(), String> {
        if self.folder.is_empty() {
            return Ok(());
        }
        if self.folder.len() < 2 || self.folder.len() > FOLDER_FILES_MAX {
            return Err(format!(
                "it states {} files, and a folder holds 2 to {FOLDER_FILES_MAX}",
                self.folder.len()
            ));
        }
        for (at, file) in self.folder.iter().enumerate() {
            if !is_folder_path(&file.path) {
                return Err(format!(
                    "`{}` is not a path inside a folder in the form the schema states",
                    file.path
                ));
            }
            if at > 0 && self.folder[at - 1].path.as_bytes() >= file.path.as_bytes() {
                return Err(format!(
                    "`{}` is not after `{}` in the paths' byte order, or is there twice",
                    file.path,
                    self.folder[at - 1].path
                ));
            }
        }
        let own: Vec<&CandidateFolderFile> = self
            .folder
            .iter()
            .filter(|file| file.path == self.file)
            .collect();
        match own.as_slice() {
            [own] if own.bytes == self.bytes && own.sha256 == self.sha256 => Ok(()),
            [_] => Err(format!(
                "`{}` is in it with another size or digest than the build's",
                self.file
            )),
            _ => Err(format!(
                "the build's own file `{}` is not in it once",
                self.file
            )),
        }
    }
}

/// The form `folder_path` states (the knowledge base's `recipe.schema.json`): relative, forward
/// slashes, each part starting with a letter, a digit or `_`, then letters, digits, ` `, `.`,
/// `_` and `-`; 1 to 256 characters. No part can be `.` or `..`, which its first character
/// already rules out.
pub fn is_folder_path(text: &str) -> bool {
    let first = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let rest = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b' ' | b'.' | b'_' | b'-');
    !text.is_empty()
        && text.len() <= FOLDER_PATH_MAX
        && text
            .split('/')
            .all(|part| part.bytes().next().is_some_and(first) && part.bytes().skip(1).all(rest))
}

/// The licence of a candidate: the tag on the repository, as its uploader set it, and the terms
/// the knowledge base's table gives — the stricter of the tag's and the model's own, where the
/// model's own is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CandidateLicence {
    /// The hub's licence tag on the repository. On a conversion it is the converter's.
    pub tag: String,
    /// With the tag `other`: the licence the repository's card names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The licence the terms are those of, as an SPDX expression.
    pub spdx: String,
    /// Its class in the licences policy.
    pub class: LicenceClass,
    /// Whether commercial use is allowed.
    pub commercial: Commercial,
    /// What it restricts, by the name of its class; `none` only for a permissive one.
    pub restricted: Restriction,
    /// What the licence restricts, in the knowledge base's own words. Absent on a permissive
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub says: Option<String>,
    /// Present when the terms are not the tag's own but the stricter licence of the model the
    /// candidate points to, and says what pointed there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<LicenceBy>,
    /// The licence of the model the candidate points to, where that is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_licence: Option<String>,
}

/// What told that a candidate's terms are its model's own and not its tag's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LicenceBy {
    /// The repository it says it was made from.
    Base,
    /// The architecture its file declares.
    Architecture,
}

impl LicenceBy {
    /// The word as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::Architecture => "architecture",
        }
    }
}

/// Whether the hub gates a repository. Its file list is public either way; its bytes need the
/// user's own hub account when it is gated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Gated {
    /// Not gated: written `false`.
    No,
    /// Access on accepting the repository's terms.
    Auto,
    /// A person approves each request.
    Manual,
}

impl Gated {
    /// Whether the repository is gated at all.
    pub const fn is_gated(self) -> bool {
        !matches!(self, Self::No)
    }
}

impl Serialize for Gated {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::No => serializer.serialize_bool(false),
            Self::Auto => serializer.serialize_str("auto"),
            Self::Manual => serializer.serialize_str("manual"),
        }
    }
}

impl<'de> Deserialize<'de> for Gated {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Value::deserialize(deserializer)? {
            Value::Bool(false) => Ok(Self::No),
            Value::String(word) if word == "auto" => Ok(Self::Auto),
            Value::String(word) if word == "manual" => Ok(Self::Manual),
            other => Err(serde::de::Error::custom(format!(
                "`gated` is `false`, `auto` or `manual`, not {other}"
            ))),
        }
    }
}

impl JsonSchema for Gated {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("CandidateGated")
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "enum": [false, "auto", "manual"] })
    }
}

/// Layer facts of a candidate without `like`, from its base model's published configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CandidateArch {
    /// How many layers it has.
    pub layers: u32,
    /// The heads of its cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kv_heads: Option<u32>,
    /// The width of a head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_dim: Option<u32>,
    /// The size of its vocabulary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vocab: Option<u64>,
}

const fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
}

const fn quant(byte: u8) -> bool {
    word(byte) || matches!(byte, b'_' | b'.' | b'-')
}

/// One part of a repository's name: it starts with a letter or a digit, holds letters, digits,
/// `-`, `.` and `_`, and is not `.` or `..` (which its first character already rules out).
fn is_repo_part(part: &str) -> bool {
    part.bytes().next().is_some_and(word)
        && part
            .bytes()
            .all(|byte| word(byte) || matches!(byte, b'-' | b'.' | b'_'))
}

/// [`REPO_PATTERN`], at most 200 characters.
pub fn is_repo(text: &str) -> bool {
    text.len() <= 200
        && text
            .split_once('/')
            .is_some_and(|(owner, name)| is_repo_part(owner) && is_repo_part(name))
}

/// [`REVISION_PATTERN`].
pub fn is_revision(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// [`FILE_PATTERN`], at most 240 characters, and no part of the path empty, `.` or `..`.
pub fn is_file(text: &str) -> bool {
    text.len() <= 240
        && text.bytes().next().is_some_and(word)
        && text
            .bytes()
            .all(|byte| word(byte) || matches!(byte, b'-' | b'.' | b'_' | b'/'))
        && text
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// [`LICENCE_TAG_PATTERN`], at most 64 characters.
pub fn is_tag(text: &str) -> bool {
    let lower = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    text.len() <= 64
        && text.bytes().next().is_some_and(lower)
        && text
            .bytes()
            .all(|byte| lower(byte) || matches!(byte, b'.' | b'+' | b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line() -> Value {
        json!({
            "repo": "Example-Org/Example-9B-GGUF",
            "revision": "0123456789abcdef0123456789abcdef01234567",
            "slot": "text",
            "licence": {
                "tag": "apache-2.0", "spdx": "Apache-2.0", "class": "permissive",
                "commercial": "yes", "restricted": "none"
            },
            "gated": false,
            "popularity": 4,
            "builds": [
                { "format": "gguf", "quant": "Q8_0", "file": "example-9b-Q8_0.gguf",
                  "bytes": 9_827_148_736_u64, "sha256": "a".repeat(64) },
                { "format": "gguf", "quant": "Q4_K_M", "file": "sub/example-9b-q4_k_m.gguf",
                  "bytes": 5_761_057_728_u64, "sha256": "b".repeat(64) }
            ],
            "base": "Example-Org/Example-9B",
            "architecture": "example2",
            "params": 9_241_705_984_u64,
            "context": 8192
        })
    }

    fn block() -> Value {
        json!({
            "schema": CANDIDATES_SCHEMA_1,
            "read": "2026-11-20",
            "count": 2, "builds": 3,
            "url": "https://hub.example/{repo}/resolve/{revision}/{file}",
            "claim": "The licence is what the uploader of the conversion tagged; it was not checked.",
            "archives": [{
                "name": "kb-1-edge-7-candidates.tar.zst", "sha256": "c".repeat(64),
                "bytes": 1024, "unpacked_bytes": 4096, "from": "00", "to": "ff"
            }]
        })
    }

    #[test]
    fn a_line_reads_and_writes_back_as_the_generator_wrote_it() {
        let source = line();
        let read: CandidateLine = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(read.check(), Ok(()));
        assert_eq!(read.gated, Gated::No);
        assert_eq!(read.builds[1].quant, "Q4_K_M");
        assert_eq!(
            read.build("q4_k_m").map(|build| build.bytes),
            Some(5_761_057_728)
        );
        assert_eq!(read.like, None);
        assert_eq!(serde_json::to_value(&read).unwrap(), source);
    }

    #[test]
    fn a_restricted_licence_carries_what_it_restricts_and_whose_terms_they_are() {
        let mut source = line();
        source["licence"] = json!({
            "tag": "other", "name": "example-terms", "spdx": "LicenseRef-Example",
            "class": "use-policy", "commercial": "limited", "restricted": "use-policy",
            "says": "Use for what the publisher's policy names is excluded.",
            "by": "architecture", "model_licence": "LicenseRef-Example"
        });
        source["gated"] = json!("manual");
        source["like"] = json!("model.example-9b");
        let read: CandidateLine = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(read.licence.class, LicenceClass::UsePolicy);
        assert_eq!(read.licence.restricted, Restriction::UsePolicy);
        assert_eq!(read.licence.by, Some(LicenceBy::Architecture));
        assert!(read.gated.is_gated());
        assert_eq!(serde_json::to_value(&read).unwrap(), source);
    }

    #[test]
    fn a_line_with_a_member_or_a_word_this_fire_does_not_know_is_not_read() {
        let mut member = line();
        member["downloads"] = json!(12);
        assert!(serde_json::from_value::<CandidateLine>(member).is_err());

        let mut parts = line();
        parts["builds"][0]["parts"] = json!([]);
        assert!(serde_json::from_value::<CandidateLine>(parts).is_err());

        let mut class = line();
        class["licence"]["class"] = json!("field-of-use");
        assert!(serde_json::from_value::<CandidateLine>(class).is_err());

        for gated in [json!(true), json!("yes"), json!(null)] {
            let mut source = line();
            source["gated"] = gated;
            assert!(serde_json::from_value::<CandidateLine>(source).is_err());
        }
    }

    #[test]
    fn a_line_whose_words_could_leave_its_repository_is_refused_by_the_check() {
        let read = |change: &dyn Fn(&mut Value)| -> Result<(), String> {
            let mut source = line();
            change(&mut source);
            serde_json::from_value::<CandidateLine>(source)
                .map_err(|error| error.to_string())?
                .check()
        };
        assert!(read(&|line| line["repo"] = json!("only-a-name")).is_err());
        assert!(read(&|line| line["repo"] = json!("owner/name/more")).is_err());
        assert!(read(&|line| line["repo"] = json!("../name")).is_err());
        assert!(read(&|line| line["repo"] = json!("owner/na me")).is_err());
        assert!(read(&|line| line["revision"] = json!("main")).is_err());
        assert!(read(&|line| line["revision"] = json!("A".repeat(40))).is_err());
        assert!(read(&|line| line["base"] = json!("owner")).is_err());
        assert!(read(&|line| line["builds"][0]["file"] = json!("../x.gguf")).is_err());
        assert!(read(&|line| line["builds"][0]["file"] = json!("a/../x.gguf")).is_err());
        assert!(read(&|line| line["builds"][0]["file"] = json!("a//x.gguf")).is_err());
        assert!(read(&|line| line["builds"][0]["file"] = json!("x.gguf?download=1")).is_err());
        assert!(read(&|line| line["builds"][0]["file"] = json!("/x.gguf")).is_err());
        assert!(read(&|line| line["builds"][0]["quant"] = json!("Q4 K")).is_err());
        assert!(read(&|line| line["builds"][1]["quant"] = json!("q8_0")).is_err());
        assert!(read(&|line| line["builds"][0]["bytes"] = json!(0)).is_err());
        assert!(read(&|line| line["builds"] = json!([])).is_err());
        assert!(read(&|line| line["popularity"] = json!(10)).is_err());
        assert!(read(&|line| line["licence"]["tag"] = json!("Apache 2.0")).is_err());
        assert_eq!(read(&|_| {}), Ok(()));
    }

    #[test]
    fn the_block_reads_gives_an_address_and_a_page_and_refuses_what_it_does_not_know() {
        // Closed, as the knowledge base's schema closes it (spec F01, D-F01-59): a member this
        // Fire does not know is not passed over.
        let mut unknown = block();
        unknown["added_later"] = json!(true);
        let refused = serde_json::from_value::<CandidatesBlock>(unknown)
            .unwrap_err()
            .to_string();
        assert!(refused.contains("added_later"), "{refused}");

        let source = block();
        let read: CandidatesBlock = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(read.schema, CANDIDATES_SCHEMA_1);
        assert_eq!(read.read.to_string(), "2026-11-20");
        assert_eq!(
            read.address("Owner/Name", &"0".repeat(40), "sub/file.gguf")
                .as_deref(),
            Some(
                format!(
                    "https://hub.example/Owner/Name/resolve/{}/sub/file.gguf",
                    "0".repeat(40)
                )
                .as_str()
            )
        );
        assert_eq!(
            read.page("Owner/Name").as_deref(),
            Some("https://hub.example/Owner/Name")
        );
        assert!(read.archives[0].holds("00") && read.archives[0].holds("ff"));
        assert!(!read.archives[0].holds("0") && !read.archives[0].holds("FF"));
        assert_eq!(serde_json::to_value(&read).unwrap(), source);

        // A release from before the sentence has none, and none is made up.
        let mut before = block();
        before.as_object_mut().unwrap().remove("claim");
        let read: CandidatesBlock = serde_json::from_value(before).unwrap();
        assert_eq!(read.claim, None);
    }

    #[test]
    fn a_form_that_does_not_name_each_place_once_gives_no_address() {
        for url in [
            "https://hub.example/{repo}/resolve/{revision}",
            "https://hub.example/{repo}/{repo}/resolve/{revision}/{file}",
            "https://hub.example/resolve/{revision}/{file}",
        ] {
            let mut source = block();
            source["url"] = json!(url);
            let read: CandidatesBlock = serde_json::from_value(source).unwrap();
            assert_eq!(
                read.address("o/n", &"0".repeat(40), "f.gguf"),
                None,
                "{url}"
            );
        }
        let mut cut = block();
        cut["archives"][0]["from"] = json!("40");
        cut["archives"][0]["to"] = json!("7f");
        let read: CandidatesBlock = serde_json::from_value(cut).unwrap();
        assert!(read.archives[0].holds("40") && read.archives[0].holds("7f"));
        assert!(!read.archives[0].holds("3f") && !read.archives[0].holds("80"));
    }

    /// A class and its restriction agree, or the line is not read: `none` exactly for a permissive
    /// class, the class's own word otherwise.
    #[test]
    fn a_licence_whose_class_and_restriction_disagree_is_not_read() {
        let mut line: CandidateLine = serde_json::from_value(line()).unwrap();
        assert!(line.check().is_ok());
        line.licence.restricted = Restriction::UsePolicy;
        assert!(line.check().unwrap_err().contains("disagree"));
        line.licence.class = LicenceClass::UsePolicy;
        assert!(line.check().is_ok());
        line.licence.restricted = Restriction::None;
        assert!(line.check().unwrap_err().contains("disagree"));
        line.licence.restricted = Restriction::NonCommercial;
        assert!(line.check().unwrap_err().contains("disagree"));
    }

    /// A folder line of `format` for `slot`, as the knowledge base's K17 generator writes one:
    /// the configuration, two weights files and the tokenizer, the build's own file the first
    /// weights file.
    fn folder_line(format: &str, slot: &str) -> Value {
        let file = |path: &str, bytes: u64, digit: char| json!({ "path": path, "bytes": bytes, "sha256": digit.to_string().repeat(64) });
        let mut line = line();
        line["repo"] = json!("Example-Org/Example-9B");
        line["slot"] = json!(slot);
        line["builds"] = json!([{
            "format": format, "quant": "BF16",
            "file": "model-00001-of-00002.safetensors",
            "bytes": 9_000_000_000_u64, "sha256": "c".repeat(64),
            "folder": [
                file("config.json", 1_000, '1'),
                file("model-00001-of-00002.safetensors", 9_000_000_000, 'c'),
                file("model-00002-of-00002.safetensors", 8_000_000_000, 'd'),
                file("tokenizer.json", 7_000_000, '2')
            ]
        }]);
        line
    }

    /// Spec F01 D-F01-61 (A-F01-35 in part): a folder line of each format, and one of the slot
    /// `embeddings`, reads and writes back as the generator wrote it, and passes the check.
    #[test]
    fn a_folder_line_of_each_format_reads_and_writes_back_as_written() {
        for (format, slot) in [
            ("safetensors", "text"),
            ("mlx", "text"),
            ("safetensors", "embeddings"),
        ] {
            let written = folder_line(format, slot);
            let read: CandidateLine = serde_json::from_value(written.clone()).unwrap();
            assert_eq!(
                serde_json::to_value(&read).unwrap(),
                written,
                "{format} {slot}"
            );
            assert_eq!(read.check(), Ok(()), "{format} {slot}");
            assert!(read.builds[0].is_folder());
        }
        // A single-file line is read as it was: no folder, written as none.
        let single: CandidateLine = serde_json::from_value(line()).unwrap();
        assert!(!single.builds.iter().any(CandidateBuild::is_folder));
        assert!(!serde_json::to_string(&single).unwrap().contains("folder"));
    }

    /// Spec F01 D-F01-61 (A-F01-35 in part): what the schema rules out of a folder line is refused
    /// by the check, which costs that line and never the tier. A build that states `folder: []`,
    /// which the schema refuses, is not read — whatever its format — where leaving `folder` out is
    /// one file.
    #[test]
    fn a_build_that_states_an_empty_folder_is_not_read() {
        for format in ["gguf", "safetensors"] {
            let mut written = folder_line(format, "text");
            written["builds"][0]["folder"] = json!([]);
            assert!(
                serde_json::from_value::<CandidateLine>(written).is_err(),
                "{format}"
            );
        }
        let mut one_file = folder_line("gguf", "text");
        one_file["builds"][0]
            .as_object_mut()
            .unwrap()
            .remove("folder");
        let read: CandidateLine = serde_json::from_value(one_file).unwrap();
        assert_eq!(read.builds[0].folder, Vec::<CandidateFolderFile>::new());
    }

    #[test]
    fn a_folder_line_that_breaks_a_rule_of_the_schema_is_refused_by_the_check() {
        let refused = |change: &dyn Fn(&mut Value), why: &str| {
            let mut written = folder_line("safetensors", "text");
            change(&mut written);
            let read: CandidateLine = serde_json::from_value(written).unwrap();
            let said = read.check().unwrap_err();
            assert!(said.contains(why), "{why}: {said}");
        };
        refused(
            &|line| line["builds"][0]["format"] = json!("gguf"),
            "states a `folder`",
        );
        refused(&|line| line["slot"] = json!("rerank"), "does not write");
        refused(
            &|line| line["builds"][0]["format"] = json!("onnx"),
            "does not write",
        );
        refused(
            &|line| {
                line["slot"] = json!("embeddings");
                line["builds"][0]["format"] = json!("mlx");
            },
            "not of the format `safetensors`",
        );
        refused(
            &|line| {
                let mut second = line["builds"][0].clone();
                second["quant"] = json!("FP8");
                line["builds"].as_array_mut().unwrap().push(second);
            },
            "more than that one build",
        );
        refused(
            &|line| line["builds"][0]["folder"][0]["path"] = json!("../config.json"),
            "not a path inside a folder",
        );
        refused(
            &|line| line["builds"][0]["folder"][3]["path"] = json!("a.json"),
            "byte order",
        );
        refused(
            &|line| line["builds"][0]["folder"][1]["bytes"] = json!(1),
            "another size or digest",
        );
        refused(
            &|line| line["builds"][0]["file"] = json!("model.safetensors"),
            "not in it once",
        );
        refused(
            &|line| {
                let one = line["builds"][0]["folder"][1].clone();
                line["builds"][0]["folder"] = json!([one]);
            },
            "a folder holds 2 to",
        );
        // A single-file format with no folder, and a folder format with none, are refused too.
        let mut gguf = line();
        gguf["builds"][0]["format"] = json!("safetensors");
        let read: CandidateLine = serde_json::from_value(gguf).unwrap();
        assert!(read.check().unwrap_err().contains("states no `folder`"));
    }
}
