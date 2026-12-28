// SPDX-License-Identifier: Apache-2.0
//! The files of the artifact store (spec F05, §10.2 and §10.3).
//!
//! The store keeps what a run fetched under the state root, in two folders of its own:
//! `store/` for files it verified against a pin of the signed release, and `downloads/` for
//! downloads that are not finished. Every file is named by the pin's SHA-256; a name on the
//! disk is never taken from a release or from a server. The two documents here are what the
//! store writes beside those files.
//!
//! "Absent" is never nought, never an empty string and never `false`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::KbRef;
use crate::kb::Sha256Hex;

/// Where the bytes of an artifact came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactSource {
    /// From a host the release's policy allows.
    Network,
    /// From a folder a developer named, for a release trusted as `development`. The size and
    /// the digest were checked against the pin all the same; a run made this way says so.
    Development,
    /// From a file found on this machine, in another program's store or a model hub's cache,
    /// whose bytes are the pin's. Nothing was downloaded, and the found file was neither moved
    /// nor changed.
    Found,
}

/// `store/refs/<sha256>.json`: which artifacts a stored file is.
///
/// It is written after the file has its stored name, and only then: a file with no reference
/// is verified again before it is given one. Two pins with the same content are one file with
/// two artifacts here, and the file goes when the last of them does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StoreRef {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The stored file's SHA-256, which is also its name.
    pub sha256: Sha256Hex,
    /// Its size, in bytes: the pin's.
    pub bytes: u64,
    /// The artifacts that are this file, by the id of their pin, in the order they were
    /// stored. At least one: a reference that would list none is removed with its file.
    pub artifacts: Vec<KbRef>,
    /// Where the bytes came from when the file was stored.
    pub source: ArtifactSource,
    /// Whether the stored file is another name of a found file rather than a copy of it
    /// (spec F05, D-F05-45): the file is then another program's too, and the store changes
    /// none of its attributes. `false` is not written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub linked: bool,
}

/// `store/refs/folders/<id>.json`: which build a laid-out folder is (spec F05, D-F05-34).
///
/// It is written last, once the folder has its place: a folder with no reference is no folder
/// of the store's. `id` is the SHA-256 of the build's list — one `<sha256> <path>` line each,
/// in the paths' byte order — so two builds with the same files under the same paths are one
/// folder, and the only names a release gives are the paths under it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FolderRef {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The folder's id, which is also its name.
    pub id: Sha256Hex,
    /// The model the build is of, as the catalog named it when the folder was laid out.
    pub model: KbRef,
    /// The build, by its main pin's id.
    pub artifact: KbRef,
    /// Every file of the folder, in the paths' byte order.
    pub files: Vec<FolderRefFile>,
}

/// One file of a laid-out folder (spec F05, D-F05-34).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FolderRefFile {
    /// Where it lies in the folder, relative to it, with forward slashes.
    pub path: String,
    /// The SHA-256 of its bytes: its pin's, and its stored file's name.
    pub sha256: Sha256Hex,
    /// Its size, in bytes: its pin's.
    pub bytes: u64,
}

/// `downloads/<sha256>.json`: what an unfinished download is of, and what to resume it
/// against. Written before the first byte of `downloads/<sha256>.part`.
///
/// How much arrived is not here: it is the length of the partial file itself. The address is
/// not here either, because the address a redirect names may carry a signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PartialRecord {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The artifact whose fetch began the download, by the id of its pin.
    pub artifact: KbRef,
    /// The pin's SHA-256: what the finished file must have.
    pub sha256: Sha256Hex,
    /// The pin's size, in bytes: how long the finished file must be.
    pub bytes: u64,
    /// What the server gave to resume against, exactly as it gave it: a strong entity tag, or
    /// a modification date. Absent: it gave neither, and the download then starts again from
    /// its first byte instead of being resumed. It is never an empty string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validator: Option<String>,
    /// Where the bytes are coming from.
    pub source: ArtifactSource,
}

/// `store/found.json`: what was read of the files found on this machine in another program's
/// store or a model hub's cache (spec F05, D-F05-46). Written only by a run that holds the lock;
/// read by anyone, and believed for a file only while that file is still what was read.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct FoundFiles {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// Every file read, in the order of their paths.
    #[serde(default)]
    pub files: Vec<FoundRecord>,
}

/// One found file that was read whole (spec F05, D-F05-46).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FoundRecord {
    /// Where it is, as the probe shows it: `~`-relative where it is under the home folder.
    pub path: String,
    /// The store the scan found it in, by the knowledge base's slug.
    pub store: KbRef,
    /// Whether that store names its files by their digest, so that it never rewrites one in
    /// place.
    pub digest_named: bool,
    /// Its size, in bytes, when it was read.
    pub bytes: u64,
    /// When it was last changed, when it was read: nanoseconds since 1970 began, UTC.
    pub modified_ns: u64,
    /// Which file it was: `unix:<device>:<file number>`, or on Windows `windows:<created>`,
    /// the nanoseconds since 1970 at which the file was made.
    pub identity: String,
    /// The SHA-256 of its bytes as they were read.
    pub sha256: Sha256Hex,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    const DIGEST: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

    #[test]
    fn a_reference_lists_the_artifacts_a_file_is() {
        let source = json!({
            "schema_version": 1, "sha256": DIGEST, "bytes": 5,
            "artifacts": ["example-9b.q4", "example-9b.q4.mirror"], "source": "network"
        });
        let read: StoreRef = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(read.artifacts.len(), 2);
        assert_eq!(read.source, ArtifactSource::Network);
        assert_eq!(serde_json::to_value(&read).unwrap(), source);
        // A digest that is not one is refused: it is a file's name.
        assert!(
            serde_json::from_value::<StoreRef>(json!({
                "sha256": "../x", "bytes": 5, "artifacts": ["a"], "source": "network"
            }))
            .is_err()
        );
    }

    #[test]
    fn a_partial_without_a_validator_says_nothing_in_its_place() {
        let source = json!({
            "schema_version": 1, "artifact": "example-9b.q4", "sha256": DIGEST, "bytes": 5,
            "source": "development"
        });
        let read: PartialRecord = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(read.validator, None);
        assert_eq!(read.source, ArtifactSource::Development);
        assert_eq!(serde_json::to_value(&read).unwrap(), source);
        let with: PartialRecord = serde_json::from_value(json!({
            "artifact": "x", "sha256": DIGEST, "bytes": 5, "validator": "\"v1\"", "source": "network"
        }))
        .unwrap();
        assert_eq!(with.validator.as_deref(), Some("\"v1\""));
        assert!(
            serde_json::from_value::<PartialRecord>(json!({
                "artifact": "x", "sha256": DIGEST, "bytes": 5, "source": "somewhere"
            }))
            .is_err()
        );
    }
}
