// SPDX-License-Identifier: Apache-2.0
//! The signed trust root of one knowledge-base release, and the unsigned channel pointer
//! (spec F03, §3.2 and §3.3).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::Channel;
use crate::kb::candidate::{CANDIDATES_SCHEMA_1, CandidatesBlock};
use crate::kb::time::KbTimestamp;
use crate::kb::vocab::SignaturePolicy;

/// A lower-case hexadecimal SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sha256Hex(String);

/// A string that is not a hexadecimal digest of the expected length.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{what}: {value}")]
pub struct HexError {
    /// What was expected.
    pub what: &'static str,
    /// The value as given.
    pub value: String,
}

impl Sha256Hex {
    /// The digest as it is written: 64 lower-case hexadecimal characters.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Sha256Hex {
    type Err = HexError;

    fn from_str(text: &str) -> Result<Self, HexError> {
        if text.len() == 64
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            Ok(Self(text.to_owned()))
        } else {
            Err(HexError {
                what: "not 64 lower-case hexadecimal characters",
                value: text.to_owned(),
            })
        }
    }
}

impl fmt::Display for Sha256Hex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for Sha256Hex {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Sha256Hex {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Cow::<'de, str>::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for Sha256Hex {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Sha256Hex")
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "pattern": "^[0-9a-f]{64}$" })
    }
}

/// A minisign key id as minisign prints it: 16 upper-case hexadecimal characters.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyIdHex(String);

impl KeyIdHex {
    /// The id as it is written.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for KeyIdHex {
    type Err = HexError;

    fn from_str(text: &str) -> Result<Self, HexError> {
        if text.len() == 16
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
        {
            Ok(Self(text.to_owned()))
        } else {
            Err(HexError {
                what: "not 16 upper-case hexadecimal characters",
                value: text.to_owned(),
            })
        }
    }
}

impl fmt::Display for KeyIdHex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for KeyIdHex {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for KeyIdHex {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Cow::<'de, str>::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for KeyIdHex {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("KeyIdHex")
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string", "pattern": "^[0-9A-F]{16}$" })
    }
}

/// `manifest.json`: the one document a knowledge-base release's trust rests on.
///
/// Fire accepts a release only if `manifest.json.minisig` verifies against the keys compiled into
/// it under the channel's policy, `release` is not below the last accepted one on the channel,
/// `expires` is in the future, the archive matches `bundle`, and every file matches its hash
/// (spec F03, §3.6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BundleManifest {
    /// The schema of this release: `ever-fire/kb@1`.
    pub schema: String,
    /// The channel this release was compiled for.
    pub channel: Channel,
    /// The anti-rollback counter: the release base plus the channel branch's commit count.
    pub release: u64,
    /// When the release was compiled, from the commit time.
    pub created: KbTimestamp,
    /// When the release stops being accepted for new system-level work.
    pub expires: KbTimestamp,
    /// The lowest version of Fire that may read this release.
    pub min_fire_version: String,
    /// Where the release was compiled from. Recorded and shown, never trusted.
    pub source: ManifestSource,
    /// The download host allowlist, lower-case host names (spec F03, D-F03-37).
    pub hosts: Vec<String>,
    /// The archive, so it can be checked before anything is unpacked.
    pub bundle: BundleArchive,
    /// Every file in the archive with its size and hash.
    pub files: Vec<BundleFile>,
    /// A second, named binding of the artifact pin list.
    pub artifacts_index: ArtifactsIndexRef,
    /// The keys announced for the following release (the rotation path).
    pub keys: ManifestKeys,
    /// Which signatures this release needs.
    pub signatures: ManifestSignatures,
    /// The unverified tier's block, exactly as the manifest writes it (spec F03, D-F03-56). It
    /// is kept as written and read through [`BundleManifest::candidates`]: the manifest is the
    /// one document a release's trust rests on, so a block this Fire cannot read costs the tier
    /// and never the release. Absent: the release has no tier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidates: Option<Value>,
    /// Fields written by a newer compiler of the same major; kept and ignored (Q-F03-8).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl BundleManifest {
    /// The archive's expected file name, as the release's asset is called.
    pub fn bundle_name(&self) -> &str {
        &self.bundle.name
    }

    /// The listed entry for a path inside the bundle.
    pub fn file(&self, path: &str) -> Option<&BundleFile> {
        self.files.iter().find(|file| file.path == path)
    }

    /// The unverified tier of this release, read (spec F03, D-F03-56).
    ///
    /// `None`: the release has none. `Some(Err(_))`: it states one this Fire cannot use — the
    /// block does not read, is of another schema than [`CANDIDATES_SCHEMA_1`], names no archive
    /// or one whose name is not of the form the schema states — with why, in a sentence. The
    /// release itself is read either way.
    pub fn candidates(&self) -> Option<Result<CandidatesBlock, String>> {
        let written = self.candidates.as_ref()?;
        Some(read_candidates(written, self))
    }
}

/// Reads a `candidates` block as written, and holds it to what a reader relies on.
fn read_candidates(written: &Value, manifest: &BundleManifest) -> Result<CandidatesBlock, String> {
    let block: CandidatesBlock = serde_json::from_value(written.clone())
        .map_err(|error| format!("the block does not fit the schema this Fire reads: {error}"))?;
    if block.schema != CANDIDATES_SCHEMA_1 {
        return Err(format!(
            "the block is of the schema `{}`, and this Fire reads `{CANDIDATES_SCHEMA_1}`",
            block.schema
        ));
    }
    if block.archives.is_empty() {
        return Err("the block names no archive".to_owned());
    }
    // An archive's name is asked of the release's source, so it is held to its form first: the
    // release's own channel and number, and nothing that is not a name.
    let stem = format!(
        "{}-candidates",
        crate::kb::release_tag(
            crate::kb::SUPPORTED_SCHEMA_MAJORS[0],
            manifest.channel,
            manifest.release
        )
    );
    for archive in &block.archives {
        let cut = archive
            .name
            .strip_prefix(&stem)
            .and_then(|rest| rest.strip_suffix(".tar.zst"));
        // An archive of folder lines says so in its name, and only one of that kind does (spec
        // F03, D-F03-62; the knowledge base's K17, R-K17-5).
        let folders = archive.kind() == crate::kb::candidate::ArchiveKind::Folder;
        let cut = cut.and_then(|rest| {
            if folders {
                rest.strip_prefix("-folders")
            } else {
                (!rest.starts_with("-folders")).then_some(rest)
            }
        });
        let named = match cut {
            Some("") => true,
            Some(shard) => shard
                .strip_prefix('-')
                .is_some_and(crate::kb::candidate::is_shard),
            None => false,
        };
        if !named {
            let stem = if folders {
                format!("{stem}-folders")
            } else {
                stem.clone()
            };
            return Err(format!(
                "the archive `{}` of kind `{}` is not named `{stem}.tar.zst`, or \
                 `{stem}-<shard>.tar.zst`",
                archive.name,
                archive.kind().as_str()
            ));
        }
        if !(crate::kb::candidate::is_shard(&archive.from)
            && crate::kb::candidate::is_shard(&archive.to)
            && archive.from <= archive.to)
        {
            return Err(format!(
                "the archive `{}` does not state the shards it holds",
                archive.name
            ));
        }
    }
    Ok(block)
}

/// Where a release was compiled from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ManifestSource {
    /// The repository, as `owner/name`.
    pub repo: String,
    /// The full commit id.
    pub commit: String,
}

/// The archive of a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BundleArchive {
    /// `kb-<major>-<channel>-<release>.tar.zst`.
    pub name: String,
    /// The archive's SHA-256.
    pub sha256: Sha256Hex,
    /// The archive's size in bytes.
    pub bytes: u64,
    /// The sum of the unpacked files' sizes.
    pub unpacked_bytes: u64,
}

/// One file inside the archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BundleFile {
    /// The path inside the bundle: relative, forward slashes, no `.` or `..` segment.
    pub path: String,
    /// The file's SHA-256.
    pub sha256: Sha256Hex,
    /// The file's size in bytes.
    pub bytes: u64,
}

/// The named binding of `index/artifacts.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ArtifactsIndexRef {
    /// Always `index/artifacts.json`.
    pub path: String,
    /// Its SHA-256, which must equal the listed one.
    pub sha256: Sha256Hex,
}

/// The rotation path: the keys a following release may be signed with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ManifestKeys {
    /// Key ids announced for the next release. Shown by Fire, never trusted by it (D-F03-3).
    pub next: Vec<KeyIdHex>,
}

/// Which signatures a release needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ManifestSignatures {
    /// The policy the release was compiled under; it must equal Fire's own for the channel.
    pub policy: SignaturePolicy,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest_json() -> Value {
        json!({
            "schema": "ever-fire/kb@1",
            "channel": "edge",
            "release": 7,
            "created": "2026-11-12T09:00:00Z",
            "expires": "2026-11-26T09:00:00Z",
            "min_fire_version": "0.1.0",
            "source": { "repo": "ever-co/fire-kb", "commit": "0123456789abcdef0123456789abcdef01234567" },
            "hosts": ["example.org", "objects.example.org"],
            "bundle": {
                "name": "kb-1-edge-7.tar.zst",
                "sha256": "a".repeat(64),
                "bytes": 2048,
                "unpacked_bytes": 8192
            },
            "files": [
                { "path": "index/articles.json", "sha256": "b".repeat(64), "bytes": 100 },
                { "path": "index/artifacts.json", "sha256": "c".repeat(64), "bytes": 50 }
            ],
            "artifacts_index": { "path": "index/artifacts.json", "sha256": "c".repeat(64) },
            "keys": { "next": ["405932B47B907F16"] },
            "signatures": { "policy": "dev-or-maintainer-and-ci" }
        })
    }

    #[test]
    fn round_trips_the_shape_the_compiler_writes() {
        let source = manifest_json();
        let manifest: BundleManifest = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(manifest.channel, Channel::Edge);
        assert_eq!(manifest.release, 7);
        assert_eq!(manifest.bundle_name(), "kb-1-edge-7.tar.zst");
        assert_eq!(manifest.created.unix_seconds(), 1_794_474_000);
        assert_eq!(
            manifest.signatures.policy,
            SignaturePolicy::DevOrMaintainerAndCi
        );
        assert_eq!(manifest.file("index/articles.json").unwrap().bytes, 100);
        assert_eq!(manifest.file("index/nothing.json"), None);
        assert_eq!(serde_json::to_value(&manifest).unwrap(), source);
    }

    #[test]
    fn keeps_a_field_a_newer_compiler_added() {
        let mut source = manifest_json();
        source["added_later"] = json!({ "by": "a newer compiler" });
        let manifest: BundleManifest = serde_json::from_value(source.clone()).unwrap();
        assert!(manifest.extra.contains_key("added_later"));
        assert_eq!(serde_json::to_value(&manifest).unwrap(), source);
    }

    fn tier() -> Value {
        json!({
            "schema": "ever-fire/candidates@1",
            "read": "2026-11-20",
            "count": 2, "builds": 3,
            "url": "https://example.org/{repo}/resolve/{revision}/{file}",
            "claim": "The licence is what the uploader tagged; it was not checked.",
            "archives": [{
                "name": "kb-1-edge-7-candidates.tar.zst", "sha256": "d".repeat(64),
                "bytes": 1024, "unpacked_bytes": 4096, "from": "00", "to": "ff"
            }]
        })
    }

    /// Spec F03, D-F03-56: the block is kept as written and read through its door.
    #[test]
    fn the_candidates_block_is_kept_as_written_and_read_through_its_door() {
        let mut source = manifest_json();
        assert!(
            serde_json::from_value::<BundleManifest>(source.clone())
                .unwrap()
                .candidates()
                .is_none(),
            "a release without the block has no tier"
        );

        source["candidates"] = tier();
        let manifest: BundleManifest = serde_json::from_value(source.clone()).unwrap();
        assert!(!manifest.extra.contains_key("candidates"));
        let block = manifest.candidates().unwrap().unwrap();
        assert_eq!((block.count, block.builds), (2, 3));
        assert_eq!(block.archives[0].bytes, 1024);
        assert_eq!(serde_json::to_value(&manifest).unwrap(), source);
    }

    /// A block this Fire cannot use costs the tier, with why, and never the manifest.
    #[test]
    fn a_candidates_block_this_fire_cannot_read_costs_the_tier_and_not_the_release() {
        let refused = |change: &dyn Fn(&mut Value)| -> String {
            let mut source = manifest_json();
            source["candidates"] = tier();
            change(&mut source["candidates"]);
            let manifest: BundleManifest = serde_json::from_value(source.clone())
                .unwrap_or_else(|error| panic!("the manifest reads: {error}"));
            assert_eq!(serde_json::to_value(&manifest).unwrap(), source);
            match manifest.candidates() {
                Some(Err(why)) => why,
                other => panic!("the tier was not refused: {other:?}"),
            }
        };
        assert!(refused(&|tier| tier["schema"] = json!("ever-fire/candidates@2")).contains("@2"));
        // The block is closed: a member this Fire does not know is a tier it cannot read, and the
        // manifest still reads and writes it back as it was (spec F01, A-F01-34).
        assert!(
            refused(&|tier| tier["future_member"] = json!({ "meaning": "unknown to v1" }))
                .contains("future_member")
        );
        assert!(
            refused(&|tier| tier["archives"][0]["future_member"] = json!(1))
                .contains("future_member")
        );
        assert!(refused(&|tier| *tier = json!("a tier")).contains("does not fit"));
        assert!(refused(&|tier| tier["archives"] = json!([])).contains("no archive"));
        assert!(
            refused(&|tier| tier["archives"][0]["sha256"] = json!("abc")).contains("does not fit")
        );
        for name in [
            "kb-1-edge-8-candidates.tar.zst",
            "kb-1-beta-7-candidates.tar.zst",
            "kb-1-edge-7-candidates-zz.tar.zst",
            "../kb-1-edge-7-candidates.tar.zst",
            "kb-1-edge-7-candidates.tar.zst/x",
            "kb-1-edge-7.tar.zst",
        ] {
            assert!(
                refused(&|tier| tier["archives"][0]["name"] = json!(name)).contains("not named"),
                "{name}"
            );
        }
        assert!(refused(&|tier| tier["archives"][0]["from"] = json!("zz")).contains("shards"));
        assert!(
            refused(&|tier| {
                tier["archives"][0]["from"] = json!("80");
                tier["archives"][0]["to"] = json!("7f");
            })
            .contains("shards")
        );

        // An archive cut by shard range is named with its first shard.
        let mut source = manifest_json();
        source["candidates"] = tier();
        source["candidates"]["archives"][0]["name"] = json!("kb-1-edge-7-candidates-40.tar.zst");
        let manifest: BundleManifest = serde_json::from_value(source).unwrap();
        assert!(manifest.candidates().unwrap().is_ok());

        // An archive of folder lines says so by its kind and its name, and they agree (spec F03,
        // D-F03-62; the knowledge base's R-K17-5).
        assert!(refused(&|tier| tier["archives"][0]["kind"] = json!("folder")).contains("of kind"));
        assert!(
            refused(&|tier| tier["archives"][0]["name"] =
                json!("kb-1-edge-7-candidates-folders.tar.zst"))
            .contains("of kind `file`")
        );
        assert!(
            refused(&|tier| tier["archives"][0]["kind"] = json!("dataset"))
                .contains("does not fit")
        );
        for name in [
            "kb-1-edge-7-candidates-folders.tar.zst",
            "kb-1-edge-7-candidates-folders-40.tar.zst",
        ] {
            let mut source = manifest_json();
            source["candidates"] = tier();
            source["candidates"]["archives"][0]["name"] = json!(name);
            source["candidates"]["archives"][0]["kind"] = json!("folder");
            let manifest: BundleManifest = serde_json::from_value(source.clone()).unwrap();
            assert_eq!(serde_json::to_value(&manifest).unwrap(), source);
            let block = manifest.candidates().unwrap().unwrap();
            assert_eq!(
                block.archives[0].kind(),
                crate::kb::candidate::ArchiveKind::Folder
            );
        }
    }

    #[test]
    fn refuses_a_malformed_digest_a_bad_key_id_and_an_unknown_policy() {
        let mut short = manifest_json();
        short["bundle"]["sha256"] = json!("abc");
        assert!(serde_json::from_value::<BundleManifest>(short).is_err());

        let mut upper = manifest_json();
        upper["files"][0]["sha256"] = json!("B".repeat(64));
        assert!(serde_json::from_value::<BundleManifest>(upper).is_err());

        let mut key = manifest_json();
        key["keys"]["next"] = json!(["405932b47b907f16"]);
        assert!(serde_json::from_value::<BundleManifest>(key).is_err());

        let mut policy = manifest_json();
        policy["signatures"]["policy"] = json!("any-one-key");
        assert!(serde_json::from_value::<BundleManifest>(policy).is_err());
    }
}
