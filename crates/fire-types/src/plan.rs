// SPDX-License-Identifier: Apache-2.0
//! The plan (`runs/<run_id>/plan.json`), in outline.
//!
//! What a plan means and how it is chosen belongs to specs F09 and F06. This module fixes the
//! shape that is written to disk, with the parts those specs own left open.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::kb::Sha256Hex;
use crate::{Intent, KbRef, MachineId, PlanId, RunId, SafetyClass, Timestamp};

/// `plan.json`: what a run intends to do. Fixed and approved before the first change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Plan {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The plan's id.
    pub plan_id: PlanId,
    /// The run the plan belongs to.
    pub run_id: RunId,
    /// The machine the plan is for.
    pub machine_id: MachineId,
    /// Release number of the knowledge base the plan was made from.
    pub kb_release: u64,
    /// Hash of the machine profile the plan was made for.
    pub profile_hash: String,
    /// The intent the plan serves.
    pub intent: Intent,
    /// One entry per slot that is set up.
    #[serde(default)]
    pub slots: Vec<PlanSlot>,
    /// The steps, in the order they run.
    #[serde(default)]
    pub steps: Vec<PlanStep>,
    /// Which slots stay loaded and which load on demand.
    #[serde(default)]
    pub residency: Residency,
    /// Sums over the whole plan, for the review.
    #[serde(default)]
    pub totals: PlanTotals,
    /// Who approved the plan and when; absent until it is approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
    /// The SHA-256 of the canonical JSON of the action list a person was shown, as 64 lower-case
    /// hexadecimal characters (spec F04, D-F04-20). The executor resolves the list again before
    /// its first action and runs it only when the digest is this one.
    ///
    /// Absent: no action list was written for this plan — every plan made before M3, and a plan
    /// whose review lists no action. Absent is never "nothing to compare": a plan without a
    /// digest is one the executor has not been shown and does not carry out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actions_sha256: Option<Sha256Hex>,
    /// The variants a failed step may switch to without a new review, in the order of the
    /// plan's steps (spec F04, D-F04-133). Empty: none, and the plan is written as it was before
    /// there could be.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternates: Vec<Alternate>,
    /// The SHA-256 of the canonical JSON of what each alternate is — its recipe, its step, its
    /// alternative, its variant and the digest of its list — in order (spec F04, D-F04-133).
    /// Absent exactly when the plan lists no alternate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternates_sha256: Option<Sha256Hex>,
}

/// A variant of the same recipe that a failed step of the plan may switch to without a new
/// review (spec F04, D-F04-133): a `switch_variant` alternative the recipe declares for that
/// step, resolved when the plan was made with the same values into a list of its own, which
/// the review shows and the approval covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Alternate {
    /// The recipe.
    pub recipe: KbRef,
    /// The id of the step of the selected variant whose failure it follows.
    pub step: String,
    /// The id of the declared alternative.
    pub alt: String,
    /// The variant it switches to, of the same recipe.
    pub variant: String,
    /// What a person is shown of each of its actions, numbered from 1. A run that switches to
    /// it numbers them after the plan's last action.
    pub actions: Vec<crate::action::ActionPreview>,
    /// The SHA-256 of the canonical JSON of its action list, numbered from 1.
    pub actions_sha256: Sha256Hex,
}

/// A value that is absent when the document does not state it **or states an empty string**.
///
/// M2 wrote `""` where there was no variant, because the field could not be absent then. An
/// empty string is a value where there is none, so it is read as what it meant (spec F01,
/// D-F01-26).
fn absent_if_empty<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.filter(|text| !text.is_empty()))
}

/// The choice for one slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlanSlot {
    /// The slot, as the knowledge base names it (text, embeddings, …).
    pub slot: String,
    /// The engine.
    pub engine: KbRef,
    /// The variant of the engine's install recipe that was selected for this machine.
    ///
    /// Absent: the release carries no recipe for the engine on this machine, so there is no
    /// variant to name. Never an empty string; one written by M2 reads as absent.
    #[serde(
        default,
        deserialize_with = "absent_if_empty",
        skip_serializing_if = "Option::is_none"
    )]
    pub variant: Option<String>,
    /// The model.
    pub model: KbRef,
    /// The model file.
    pub artifact: KbRef,
    /// The context length that will be served, where the slot has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// Where the model's memory goes, per device (`ram`, or a stable device id).
    #[serde(default)]
    pub placement: BTreeMap<String, Placement>,
    /// The estimate shown before download.
    pub estimate: Estimate,
    /// Who made the choice.
    pub chosen_by: ChosenBy,
    /// The reason, in one sentence, as shown to the user.
    #[serde(default)]
    pub why: String,
}

/// Memory planned on one device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Placement {
    /// Bytes of model weights.
    #[serde(default)]
    pub weights_bytes: u64,
    /// Bytes of context cache, where the device holds any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kv_bytes: Option<u64>,
}

/// An estimate with its evidence level. The metrics depend on the model type (spec F06).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Estimate {
    /// How much the numbers can be trusted.
    pub level: EvidenceLevel,
    /// Metric name → value or `[low, high]` range.
    #[serde(flatten)]
    pub metrics: BTreeMap<String, Value>,
}

/// Where an estimate's numbers come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceLevel {
    /// From the knowledge base's priors and the probe's measurements.
    Prior,
    /// From a short calibration run on the installed engine.
    Calibrated,
    /// From a benchmark of this exact model file on this machine or the same device.
    Measured,
}

/// Who made a choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChosenBy {
    /// The brain picked among validated candidates.
    Brain,
    /// The knowledge base's deterministic default.
    Default,
    /// The user picked it.
    User,
}

/// One step of the plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanStep {
    /// Position in the plan, from 1.
    pub n: u32,
    /// What is run: a recipe, as the knowledge base names it (`<subject>/<verb>`), or one of
    /// Fire's built-in actions, named `<area>/<action>` (see [`PlanStep::builtin`]).
    pub recipe: KbRef,
    /// The recipe variant selected for this machine. Absent for a built-in action, which has no
    /// variant. Never an empty string.
    #[serde(
        default,
        deserialize_with = "absent_if_empty",
        skip_serializing_if = "Option::is_none"
    )]
    pub variant: Option<String>,
    /// The highest safety class among the recipe's steps.
    pub safety: SafetyClass,
    /// Consent flags the step needs (a licence, a large download, …).
    #[serde(default)]
    pub consent: Vec<String>,
    /// What the step downloads.
    #[serde(default)]
    pub downloads: Vec<PlanDownload>,
    /// How the step is undone.
    pub undo: UndoKind,
    /// Why the selected variant needs an administrator, when it does (spec F04, D-F04-102;
    /// spec F09, D-F09-79): the variants that need none and give less, or that none can be used
    /// here. Absent: it needs none, or the step is a built-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elevated_because: Option<String>,
    /// The variant a higher grant would select instead of this one, and the class it needs
    /// (spec F09, D-F09-79). Absent: no grant would change the selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with_grant: Option<GrantOffer>,
    /// The slots this step serves when more than one asked for it — the same engine installed
    /// for two slots is one step, at its first place (spec F09, D-F09-98). Empty: it serves one
    /// slot, or the plan has one, and the step is written as it was before there could be.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_by: Vec<String>,
}

/// What a higher grant would change of one step's selection (spec F09, D-F09-79).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GrantOffer {
    /// The class the grant would have to reach.
    pub class: SafetyClass,
    /// The variant it would select.
    pub variant: String,
}

impl PlanStep {
    /// The built-in action this step is, when it is one and not a recipe.
    pub fn builtin(&self) -> Option<BuiltinAction> {
        BuiltinAction::from_ref(&self.recipe)
    }
}

/// Fire's own actions that are no step of any recipe (spec F04, D-F04-38).
///
/// A built-in is named `<area>/<action>`, which no recipe id can be: a recipe id begins with an
/// article id, and an article id has a dot in it. The list is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum BuiltinAction {
    /// Fetch the model file the plan names for a slot into the store. Carried out exactly as a
    /// `fetch` step; its inverse is `remove_artifact`, which a default undo keeps once the file
    /// is verified.
    #[serde(rename = "store/model")]
    StoreModel,
    /// Lay out the folder of the build the plan names for a slot, from the files the
    /// `store/model` steps before it stored (spec F04, D-F04-175; spec F05, D-F05-34). It
    /// fetches nothing; its inverse is `remove_model_folder`, which removes the folder and
    /// never a stored file.
    #[serde(rename = "store/model_folder")]
    StoreModelFolder,
    /// Write `active.json`: what is configured now, when a run publishes (spec F09,
    /// D-F09-55). It is no action of a plan's list: the run makes it itself, as an effect
    /// with its inverse, once everything the list asked for stands.
    PublishActive,
    /// Write `machine/calibration.json`: what a benchmark of the run measured of this
    /// machine, in the form the estimator reads (spec F06, D-F06-40). It is no action of a
    /// plan's list: the run writes it in `BENCH`, as an effect with its inverse, right after
    /// the record it rests on.
    #[serde(rename = "calibrate/machine")]
    CalibrateMachine,
    /// Replace an instance's `service.json` with the configuration a tuning kept (spec F06,
    /// D-F06-41; spec F10, D-F10-61). It is no action of a plan's list: the run makes it in
    /// `TUNE`, as an effect with its inverse, when the configuration the engine is left in is
    /// not the one its record holds.
    #[serde(rename = "tune/keep")]
    TuneKeep,
    /// Write `machine/tuned.json`: what a tuning of the run kept, by its key, so that the next
    /// tuning with that key tries only what was kept (spec F06, D-F06-110). It is no action of
    /// a plan's list: the run writes it in `TUNE`, as an effect with its inverse, after the
    /// tuning ended.
    #[serde(rename = "tune/remember")]
    TuneRemember,
    /// A rule of the Windows firewall that keeps an engine's program off the network (spec
    /// F10, D-F10-69): placed right after the `register` of a service whose definition states
    /// `network: none`, when the plan is for Windows, the grant reaches S3 and the helper is
    /// there. Carried out by the helper; its undo record is `remove_firewall_rule`.
    #[serde(rename = "os/firewall")]
    Firewall,
}

impl BuiltinAction {
    /// The name a plan step and a journal line carry in `recipe`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StoreModel => "store/model",
            Self::StoreModelFolder => "store/model_folder",
            Self::Firewall => "os/firewall",
            Self::PublishActive => "publish/active",
            Self::CalibrateMachine => "calibrate/machine",
            Self::TuneKeep => "tune/keep",
            Self::TuneRemember => "tune/remember",
        }
    }

    /// The built-in a reference names, if it names one.
    pub fn from_ref(reference: &KbRef) -> Option<Self> {
        [
            Self::StoreModel,
            Self::StoreModelFolder,
            Self::PublishActive,
            Self::CalibrateMachine,
            Self::TuneKeep,
            Self::TuneRemember,
        ]
        .into_iter()
        .find(|builtin| reference.as_str() == builtin.as_str())
    }
}

/// One download of a step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PlanDownload {
    /// The artifact.
    pub artifact: KbRef,
    /// Its size in bytes.
    pub bytes: u64,
}

/// How a step is undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UndoKind {
    /// Fire derives the inverse from what it recorded.
    Auto,
    /// Fire derives the inverse, and a default undo does **not** apply it: what the step
    /// fetched is kept, stays accounted for by its undo record, and is removed only when its
    /// removal is asked for (spec F04, D-F04-26). It is what a verified model file is.
    Kept,
    /// The recipe declares how to undo it.
    Declared,
    /// It cannot be undone; the review says so before approval.
    Irreversible,
    /// Nothing to undo.
    None,
}

/// Which slots stay loaded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Residency {
    /// Slots that stay loaded.
    #[serde(default)]
    pub resident: Vec<String>,
    /// Slots that load when a request arrives.
    #[serde(default)]
    pub on_demand: Vec<String>,
    /// Seconds without a request after which an on-demand slot unloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_unload_s: Option<u64>,
    /// The id of the knowledge base's residency rule the split came from (spec F09, D-F09-95).
    /// Absent: no rule held, or the release carries no residency policy, and the fallback
    /// applied — `text` resident, every other slot on demand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
}

/// Sums over the plan.
///
/// A total nobody worked out is **absent**. It is never written as nought, because nought is an
/// answer: "no reboot" and "no time at all" (spec F01, D-F01-28).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PlanTotals {
    /// Bytes to download: the sum over the plan's downloads whose size the release states.
    #[serde(default)]
    pub download_bytes: u64,
    /// Bytes on disk after the run.
    #[serde(default)]
    pub disk_bytes: u64,
    /// How many times the user is asked for elevation: the steps of class S3 and above.
    #[serde(default)]
    pub elevations: u32,
    /// How many reboots the plan needs. Absent: not worked out. `0` means the plan was checked
    /// and needs none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reboots: Option<u32>,
    /// Expected duration in whole minutes, `[low, high]`, with `low` at most `high`. Absent: not
    /// estimated. `[0, 0]` is not an estimate and is never written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<[u32; 2]>,
}

impl<'de> Deserialize<'de> for PlanTotals {
    /// Reads the totals, and reads the pair M2 wrote for "not worked out" as what it meant.
    ///
    /// Until M3 the two fields could not be absent, and every plan and review on disk holds
    /// `"minutes": [0, 0]` and `"reboots": 0`, which no step of that milestone computed. Nothing
    /// takes no time, so `[0, 0]` can only be that marker: a document that holds it states no
    /// duration, and a `reboots` of nought beside it is the same marker and states no count.
    /// A `reboots` of nought beside a real duration, or beside none, is a count and is kept.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct OnDisk {
            #[serde(default)]
            download_bytes: u64,
            #[serde(default)]
            disk_bytes: u64,
            #[serde(default)]
            elevations: u32,
            #[serde(default)]
            reboots: Option<u32>,
            #[serde(default)]
            minutes: Option<[u32; 2]>,
        }
        let read = OnDisk::deserialize(deserializer)?;
        let written_before_absence = read.minutes == Some([0, 0]);
        Ok(Self {
            download_bytes: read.download_bytes,
            disk_bytes: read.disk_bytes,
            elevations: read.elevations,
            reboots: read
                .reboots
                .filter(|count| !(written_before_absence && *count == 0)),
            minutes: read.minutes.filter(|_| !written_before_absence),
        })
    }
}

/// Who approved a plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Approval {
    /// The user, or a policy.
    pub by: ApprovedBy,
    /// When.
    pub at: Timestamp,
    /// The highest class an action of the run may have, as it was granted (spec F09,
    /// D-F09-76). Absent: S2, which is what every approval written before M4 means.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_class: Option<SafetyClass>,
    /// The consent flags given with the approval. A run that is carried on — by a resume hook
    /// too, which gives none — has them (spec F09, D-F09-76).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub consent: Vec<crate::kb::ConsentFlag>,
    /// The policy that approved, when `by` is `policy` (spec F19, D-F19-11): the attachment and
    /// its revision. Written only with `by: policy`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<ApprovalPolicy>,
}

/// Which policy approved a plan (spec F19, D-F19-11). Both absent: the person's own settings
/// (`policy.risky_steps: auto` with no attachment).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ApprovalPolicy {
    /// The attachment whose policy approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<crate::AttachmentId>,
    /// Its revision at the approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
}

impl Approval {
    /// The class this approval grants: what it records, and S2 when it records none.
    pub fn granted(&self) -> SafetyClass {
        self.max_class.unwrap_or(SafetyClass::S2)
    }
}

/// Who may approve a plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovedBy {
    /// A person approved it in the review.
    User,
    /// A policy approved it (managed mode).
    Policy,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The outline of the design, with neutral names.
    fn outline() -> Value {
        json!({
            "schema_version": 1,
            "plan_id": "pln_01JD3W5N8Q0000000000000001",
            "run_id": "run_01JD3W5N8Q0000000000000002",
            "machine_id": "mch_01JD3W5N8Q0000000000000003",
            "kb_release": 412,
            "profile_hash": "9c1e",
            "intent": "balanced",
            "slots": [{
                "slot": "text",
                "engine": "engine.example",
                "variant": "win-x64-gpu",
                "model": "model.example-9b",
                "artifact": "example-9b.q4",
                "context": 16384,
                "placement": {
                    "gpu:pci:0000:01:00.0": { "weights_bytes": 5, "kv_bytes": 2 },
                    "ram": { "weights_bytes": 0 }
                },
                "estimate": { "level": "prior", "tg_tps": [35, 40] },
                "chosen_by": "brain",
                "why": "Largest model that fits fully in GPU memory at this context."
            }],
            "steps": [{
                "n": 1,
                "recipe": "engine.example/install",
                "variant": "win-x64-gpu",
                "safety": "S1",
                "consent": [],
                "downloads": [{ "artifact": "engine-example.win-x64", "bytes": 10 }],
                "undo": "auto"
            }],
            "residency": { "resident": ["text"], "on_demand": ["stt"], "idle_unload_s": 600 },
            "totals": {
                "download_bytes": 10, "disk_bytes": 20, "elevations": 0, "reboots": 0,
                "minutes": [6, 12]
            },
            "approval": { "by": "user", "at": "2026-11-12T10:00:00.000Z" }
        })
    }

    #[test]
    fn the_outline_round_trips() {
        let plan: Plan = serde_json::from_value(outline()).unwrap();
        assert_eq!(plan.steps[0].safety, SafetyClass::S1);
        assert_eq!(plan.slots[0].estimate.level, EvidenceLevel::Prior);
        assert_eq!(plan.slots[0].estimate.metrics["tg_tps"], json!([35, 40]));
        // A real estimate beside a count of nought: both are answers and both are kept.
        assert_eq!(plan.totals.minutes, Some([6, 12]));
        assert_eq!(plan.totals.reboots, Some(0));
        assert_eq!(plan.actions_sha256, None);
        assert_eq!(serde_json::to_value(&plan).unwrap(), outline());
    }

    /// `plan.json` exactly as M2 wrote it for a machine whose engine had no recipe: an empty
    /// variant, and nought for the two totals nobody worked out.
    fn as_m2_wrote_it() -> Value {
        let mut source = outline();
        source["slots"][0]["variant"] = json!("");
        source["steps"] = json!([]);
        source["totals"] = json!({
            "download_bytes": 10, "disk_bytes": 10, "elevations": 0, "reboots": 0,
            "minutes": [0, 0]
        });
        source.as_object_mut().unwrap().remove("approval");
        source
    }

    #[test]
    fn a_plan_written_before_absence_reads_and_says_unknown() {
        let plan: Plan = serde_json::from_value(as_m2_wrote_it()).unwrap();
        // Read as what they meant, not as what they said.
        assert_eq!(plan.slots[0].variant, None);
        assert_eq!(plan.totals.minutes, None);
        assert_eq!(plan.totals.reboots, None);
        // What was computed stays.
        assert_eq!(plan.totals.download_bytes, 10);
        assert_eq!(plan.totals.elevations, 0);

        // Written again, the unknowns are absent: no nought, no empty string, no null.
        let written = serde_json::to_value(&plan).unwrap();
        let totals = written["totals"].as_object().unwrap();
        assert!(!totals.contains_key("minutes"));
        assert!(!totals.contains_key("reboots"));
        assert!(
            !written["slots"][0]
                .as_object()
                .unwrap()
                .contains_key("variant")
        );
    }

    #[test]
    fn unknown_totals_are_absent_and_a_null_reads_as_absent() {
        let unknown = PlanTotals {
            download_bytes: 5,
            disk_bytes: 5,
            ..PlanTotals::default()
        };
        assert_eq!(
            serde_json::to_value(&unknown).unwrap(),
            json!({ "download_bytes": 5, "disk_bytes": 5, "elevations": 0 })
        );
        let read: PlanTotals =
            serde_json::from_value(json!({ "minutes": null, "reboots": null })).unwrap();
        assert_eq!(read, PlanTotals::default());
        // A count of nought with no duration beside it is a count.
        let counted: PlanTotals = serde_json::from_value(json!({ "reboots": 0 })).unwrap();
        assert_eq!(counted.reboots, Some(0));
        // A reboot that was counted survives the old marker beside it.
        let mixed: PlanTotals =
            serde_json::from_value(json!({ "reboots": 1, "minutes": [0, 0] })).unwrap();
        assert_eq!((mixed.reboots, mixed.minutes), (Some(1), None));
    }

    #[test]
    fn a_built_in_step_has_no_variant_and_names_itself() {
        let step: PlanStep = serde_json::from_value(json!({
            "n": 2, "recipe": "store/model", "safety": "S1",
            "consent": ["large_download"],
            "downloads": [{ "artifact": "example-9b.q4", "bytes": 5 }],
            "undo": "kept"
        }))
        .unwrap();
        assert_eq!(step.builtin(), Some(BuiltinAction::StoreModel));
        assert_eq!(step.variant, None);
        assert_eq!(step.undo, UndoKind::Kept);
        assert!(
            !serde_json::to_value(&step)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("variant")
        );

        let of_a_recipe: Plan = serde_json::from_value(outline()).unwrap();
        assert_eq!(of_a_recipe.steps[0].builtin(), None);
        assert_eq!(of_a_recipe.steps[0].variant.as_deref(), Some("win-x64-gpu"));
        // The name is the one a plan carries, and no recipe id can be it: it has no dot.
        assert_eq!(
            serde_json::to_value(BuiltinAction::StoreModel).unwrap(),
            json!(BuiltinAction::StoreModel.as_str())
        );
        assert!(!BuiltinAction::StoreModel.as_str().contains('.'));

        // The folder of a build is laid out by a built-in of its own, which downloads nothing.
        let folder: PlanStep = serde_json::from_value(json!({
            "n": 4, "recipe": "store/model_folder", "safety": "S1", "undo": "auto"
        }))
        .unwrap();
        assert_eq!(folder.builtin(), Some(BuiltinAction::StoreModelFolder));
        assert_eq!(
            serde_json::to_value(BuiltinAction::StoreModelFolder).unwrap(),
            json!("store/model_folder")
        );
    }

    #[test]
    fn the_digest_of_the_action_list_is_a_digest_or_absent() {
        let mut source = outline();
        let digest = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        source["actions_sha256"] = json!(digest);
        let plan: Plan = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(plan.actions_sha256.as_ref().unwrap().as_str(), digest);
        assert_eq!(serde_json::to_value(&plan).unwrap(), source);
        // An empty string is not "no digest": it is refused.
        source["actions_sha256"] = json!("");
        assert!(serde_json::from_value::<Plan>(source).is_err());
    }

    #[test]
    fn a_plan_can_be_unapproved_and_empty() {
        let mut source = outline();
        let object = source.as_object_mut().unwrap();
        for key in ["slots", "steps", "residency", "totals", "approval"] {
            object.remove(key);
        }
        let plan: Plan = serde_json::from_value(source).unwrap();
        assert!(plan.approval.is_none());
        assert_eq!(plan.steps.len(), 0);
    }

    #[test]
    fn a_residency_names_its_rule_and_a_shared_step_its_slots_only_when_there_are() {
        // A plan's residency and step as M5 wrote them.
        let residency: Residency = serde_json::from_value(
            json!({ "resident": ["text"], "on_demand": ["stt"], "idle_unload_s": 600 }),
        )
        .unwrap();
        assert_eq!(residency.rule, None);
        assert_eq!(
            serde_json::to_value(&residency).unwrap(),
            json!({ "resident": ["text"], "on_demand": ["stt"], "idle_unload_s": 600 })
        );
        let ruled = Residency {
            rule: Some("medium".to_owned()),
            ..residency
        };
        assert_eq!(
            serde_json::to_value(&ruled).unwrap()["rule"],
            json!("medium")
        );

        let step: PlanStep = serde_json::from_value(json!({
            "n": 1, "recipe": "engine.example/install", "safety": "S1",
            "consent": [], "downloads": [], "undo": "auto"
        }))
        .unwrap();
        assert_eq!(step.shared_by, Vec::<String>::new());
        assert!(
            !serde_json::to_value(&step)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("shared_by")
        );
        let shared = PlanStep {
            shared_by: vec!["text".to_owned(), "embeddings".to_owned()],
            ..step
        };
        assert_eq!(
            serde_json::to_value(&shared).unwrap()["shared_by"],
            json!(["text", "embeddings"])
        );
    }
}
