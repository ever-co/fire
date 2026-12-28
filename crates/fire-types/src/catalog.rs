// SPDX-License-Identifier: Apache-2.0
//! The model catalog as Fire reads it, and what a model would cost on disk (spec F05).
//!
//! The knowledge base's model entries name their files by id only; size, address and digest live
//! in the artifact pins. A [`CatalogEntry`] is an entry with those two joined, and with everything
//! that did not join said out loud as a coded [`CatalogProblem`]: an entry Fire cannot read, a
//! file with no pin, a text model without the fields the memory planner needs. Nothing is dropped
//! in silence and nothing missing is filled in.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::KbRef;
use crate::kb::model::{ArtifactTrust, KbModelFormat, LicenceClass, ModelEntry, Restriction};
use crate::profile::StorageRole;

/// The catalog of one knowledge-base release.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Catalog {
    /// Every model entry that could be read, in the order the release lists them (sorted by id).
    #[serde(default)]
    pub entries: Vec<CatalogEntry>,
    /// What could not be read, or did not join. An entry named here with
    /// [`CatalogProblemCode::EntryUnreadable`] is not in `entries` at all.
    #[serde(default)]
    pub problems: Vec<CatalogProblem>,
}

impl Catalog {
    /// The entry of one model.
    pub fn entry(&self, model: &str) -> Option<&CatalogEntry> {
        self.entries.iter().find(|entry| entry.model.id == model)
    }
}

/// One model with its files resolved against the artifact pins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogEntry {
    /// The entry, exactly as the knowledge base wrote it.
    pub model: ModelEntry,
    /// The licence class of the model's family, when the release carries the family.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence_class: Option<LicenceClass>,
    /// The model's files, in the entry's order, each with what its pin says.
    pub artifacts: Vec<CatalogArtifact>,
}

impl CatalogEntry {
    /// The file with this artifact id.
    pub fn artifact(&self, id: &str) -> Option<&CatalogArtifact> {
        self.artifacts
            .iter()
            .find(|found| found.artifact.as_str() == id)
    }
}

/// One file of a model: what the entry says about it, and what its pin says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogArtifact {
    /// The pin's id.
    pub artifact: KbRef,
    /// The file format.
    pub format: KbModelFormat,
    /// The quantisation's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quant: Option<String>,
    /// Bits per weight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpw: Option<f64>,
    /// Who made the file.
    pub trust: ArtifactTrust,
    /// The engines that load it.
    pub engines: Vec<KbRef>,
    /// The file's size, from the pin. Absent when the release has no pin for it — and then the
    /// file can be neither planned nor fetched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// The file's SHA-256, from the pin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Whether the host hands the file only to an account that accepted the publisher's terms,
    /// from the pin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gated: Option<bool>,
    /// What the pin says the licence restricts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restricted: Option<Restriction>,
    /// Whether the user has to accept a licence before the download, from the pin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_acceptance: Option<bool>,
    /// The other files the model is loaded from beside this one — a text encoder, a decoder, a
    /// speech codec — each with its pin's size (the knowledge base's `parts`, its R-K07-4; spec
    /// F06, D-F06-77). Empty: the model is this one file, as every file before M6.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<CatalogPart>,
    /// The build's folder: every file of it, by its path, each with its pin's size and digest
    /// (spec F05, D-F05-34). Then `bytes` is the sum of them, and the build is handed to an
    /// engine as the folder the store lays out, never as one file. Empty: the build is one
    /// file, or its folder was refused and a problem says why. Never stated with `parts`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folder: Vec<CatalogFolderFile>,
    /// For a build of a model nobody has run, that a person took: where it is from on the hub,
    /// and its licence as the tier states it (spec F12, D-F12-144). Absent for every curated
    /// file, and wherever the catalogue is read without the release's tier block: the planner's
    /// own reading leaves it out, and a document fills it in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untested: Option<crate::candidate::Untested>,
}

/// One file of a build that is a folder, as its pin states it (spec F05, D-F05-34).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogFolderFile {
    /// Where the file lies in the folder, relative to it, with forward slashes: held to the
    /// form of D-F05-34 before the catalog lists it.
    pub path: String,
    /// The file's pin.
    pub artifact: KbRef,
    /// Its size, from the pin.
    pub bytes: u64,
    /// Its SHA-256, from the pin.
    pub sha256: String,
}

/// One part of a model's files, as its pin states it (spec F06, D-F06-77).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogPart {
    /// What the part is to the model, as the entry names it (`text-encoder`, `vae`, `mmproj`).
    pub role: String,
    /// The part's pin.
    pub artifact: KbRef,
    /// Its size, from the pin. Absent when the release has no pin for it — and then the model
    /// can be neither planned nor fetched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

/// Something in the catalog that could not be read, or did not join.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CatalogProblem {
    /// What is wrong, as a stable code.
    pub code: CatalogProblemCode,
    /// The id of the entry, family or artifact it is about.
    pub subject: String,
    /// What is wrong, in a sentence.
    pub detail: String,
    /// The slot of the model it is about, where the entry names one this Fire reads (spec F03,
    /// D-F03-63): the ranking of that slot says it. Absent: it is about no model, or about an
    /// entry whose slot is no word this Fire reads, which every slot's ranking says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<crate::kb::Slot>,
}

/// What can be wrong with a catalog entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CatalogProblemCode {
    /// The release's catalog could not be read at all.
    CatalogUnreadable,
    /// A model entry does not fit the schema this Fire reads. It is left out.
    EntryUnreadable,
    /// A family article does not fit the schema this Fire reads.
    FamilyUnreadable,
    /// A model names a family the release does not carry.
    FamilyMissing,
    /// A model names a file the release has no pin for.
    PinMissing,
    /// A model names a pin that is not a model file.
    PinNotAModelFile,
    /// A build's folder is not one this Fire lays out: a path of a form D-F05-34 refuses, two
    /// paths that are one name, a member this Fire does not read, or `parts` beside it. The
    /// build is not offered; the other builds and models are read as before.
    FolderPathRefused,
    /// A text model lacks its context or its layers, which the memory planner cannot do without.
    PlanningFieldsMissing,
    /// A build of a model entry does not fit the schema this Fire reads: a format, a trust or a
    /// member of its folder in a word of a newer knowledge base, or a shape this Fire does not
    /// know (spec F03, D-F03-63). That build is not offered; the model's other builds are.
    BuildUnreadable,
    /// A quality row or a hint of a model entry does not fit the schema this Fire reads (spec
    /// F03, D-F03-63). It is left out; the rest of the entry is read.
    PartUnreadable,
}

// ── disk planning ────────────────────────────────────────────────────────────

/// What fetching one model file would cost, against the free space the probe reported.
///
/// Nothing here downloads, reserves or writes anything: it is arithmetic over the pin's size and
/// the profile's volumes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DiskPlan {
    /// The file.
    pub artifact: KbRef,
    /// Bytes that would arrive over the network.
    pub download_bytes: u64,
    /// Bytes the file occupies once it is in the store.
    pub disk_bytes: u64,
    /// Whether the download is at or above the size the knowledge base asks consent for. Absent
    /// when the knowledge base states no such size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub large_download: Option<bool>,
    /// The volume the model store is on, by its device id. Absent when the probe marked none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Whether the file fits on the target volume. Absent when there is no target or the volume's
    /// free space is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fits: Option<bool>,
    /// The same question for every volume the probe reported, in its order.
    pub volumes: Vec<VolumeFit>,
    /// What could not be worked out, and why.
    #[serde(default)]
    pub problems: Vec<DiskProblem>,
}

/// Whether one file fits on one volume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VolumeFit {
    /// The volume's stable device id.
    pub id: String,
    /// Its mount point.
    pub mount: String,
    /// What Fire keeps on it.
    #[serde(default)]
    pub holds: Vec<StorageRole>,
    /// Free space as the probe reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_bytes: Option<u64>,
    /// Free space left once the file is there. Absent when it does not fit or the free space is
    /// not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_after_bytes: Option<u64>,
    /// Whether the file fits. Absent when the free space is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fits: Option<bool>,
    /// Whether the volume can be written at all: false for one the probe reports as read-only.
    /// Absent when the probe could not tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writable: Option<bool>,
}

/// Something the disk plan could not work out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DiskProblem {
    /// What is wrong, as a stable code.
    pub code: DiskProblemCode,
    /// What is wrong, in a sentence.
    pub detail: String,
}

/// What a disk plan may be unable to work out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiskProblemCode {
    /// The release has no pin for the file, so its size is not known.
    SizeUnknown,
    /// The probe marked no volume as holding the model store.
    NoStoreVolume,
    /// The store's volume did not report its free space.
    FreeSpaceUnknown,
    /// The store's volume is read-only.
    StoreVolumeReadOnly,
    /// The file is larger than the free space on the store's volume.
    DoesNotFit,
    /// The knowledge base states no large-download size, so that consent cannot be judged.
    LargeDownloadSizeNotStated,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_disk_plan_round_trips_and_leaves_out_what_is_not_known() {
        let source = json!({
            "artifact": "example-9b.gguf.q4-k-m",
            "download_bytes": 10,
            "disk_bytes": 10,
            "volumes": [{ "id": "storage:/", "mount": "/", "holds": ["system", "model_store"] }],
            "problems": [{ "code": "FREE_SPACE_UNKNOWN", "detail": "The volume did not report its free space." }]
        });
        let plan: DiskPlan = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(plan.fits, None);
        assert_eq!(plan.large_download, None);
        assert_eq!(
            plan.volumes[0].holds,
            [StorageRole::System, StorageRole::ModelStore]
        );
        assert_eq!(plan.problems[0].code, DiskProblemCode::FreeSpaceUnknown);
        assert_eq!(serde_json::to_value(&plan).unwrap(), source);
    }

    #[test]
    fn a_problem_code_is_written_in_capitals() {
        assert_eq!(
            serde_json::to_value(CatalogProblemCode::PinNotAModelFile).unwrap(),
            json!("PIN_NOT_A_MODEL_FILE")
        );
        assert!(serde_json::from_value::<CatalogProblemCode>(json!("SOMETHING_ELSE")).is_err());
    }

    #[test]
    fn an_empty_catalog_is_a_catalog() {
        let catalog: Catalog = serde_json::from_value(json!({})).unwrap();
        assert_eq!(catalog.entries.len(), 0);
        assert!(catalog.entry("model.example").is_none());
    }
}
