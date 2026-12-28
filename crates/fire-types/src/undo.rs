// SPDX-License-Identifier: Apache-2.0
//! Undo records (`runs/<run_id>/undo.jsonl`): one line per effect — the inverse action and the
//! captured before-state.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::kb::Sha256Hex;
use crate::recipe::ServiceOp;
use crate::{ActionCode, KbRef, RunId, SafetyClass, ServiceId, StepRef, Timestamp};

/// One line of a run's undo log. Appended before the effect is applied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UndoRecord {
    /// Position in the undo log, from 1. Assigned when the record is appended.
    pub seq: u64,
    /// When the record was written.
    pub at: Timestamp,
    /// The run.
    pub run_id: RunId,
    /// The journal record of the effect this record undoes.
    pub journal_seq: u64,
    /// The step that made the effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<StepRef>,
    /// The safety class of the effect; undoing it needs the same rights.
    pub safety: SafetyClass,
    /// The inverse action.
    pub action: UndoAction,
    /// What was there before, when the inverse needs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<BeforeState>,
}

/// The inverse of one effect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum UndoAction {
    /// Delete something the step created.
    RemovePath {
        /// The path; relative to the state root when inside it.
        path: String,
        /// A file or a folder.
        kind: PathKind,
    },
    /// Put a file back as it was (see `before`), or delete it if it did not exist.
    RestoreFile {
        /// The path; relative to the state root when inside it.
        path: String,
    },
    /// Put one operating-system setting back to its previous value (see `before`).
    RestoreSetting {
        /// The kind of setting, from the step's typed vocabulary.
        setting: String,
        /// Which setting.
        key: String,
    },
    /// Drop a reference to a file Fire did not create. The file itself is never touched.
    DropReference {
        /// The reference.
        reference: String,
    },
    /// Remove an artifact Fire fetched into its store: the stored file, its reference and any
    /// partial download (spec F04, D-F04-24). The opposite case of `drop_reference`: the file
    /// is Fire's own.
    ///
    /// For the record of a verified model file the handler may answer **kept** instead of
    /// removing it; the record then stays open for a later replay (spec F01, D-F01-27).
    RemoveArtifact {
        /// The artifact, by the id of its pin in the release. Never a path and never an address.
        artifact: KbRef,
    },
    /// Remove the folder the store laid out for a build of several files, and the folder's
    /// reference (spec F05, D-F05-34; spec F04, D-F04-175). The stored files it was laid out
    /// from are not this record's: each goes, or is kept, by its own `remove_artifact`.
    RemoveModelFolder {
        /// The build, by the id of its main pin.
        artifact: KbRef,
        /// The folder, by its id: the SHA-256 of the build's list of digests and paths. Never
        /// a path — the store says where a folder of that id lies.
        folder: Sha256Hex,
    },
    /// Apply the inverse operation to a service **instance**.
    Service {
        /// The inverse operation: `stop` for a `start`, `unregister` for a `register`.
        operation: ServiceOp,
        /// The instance, `svc_<ULID>`. Never a definition's slug: a definition is the knowledge
        /// base's and is carried as a `KbRef`; an instance is Fire's (spec F10, D-F10-8).
        service: ServiceId,
    },
    /// Remove the packages this step installed.
    RemovePackages {
        /// The package manager.
        manager: String,
        /// The packages.
        packages: Vec<String>,
    },
    /// Remove a link Fire made, and never what it names (spec F04, D-F04-85, D-F04-130).
    RemoveLink {
        /// The link, relative to the state root.
        path: String,
        /// The stored file it names, by its pin's id: what tells a hard link on Windows from
        /// another file at the same path. Absent on a record written before it was kept.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        artifact: Option<KbRef>,
    },
    /// Remove the one-shot resume of a run that waited for a restart (spec F04, D-F04-84).
    /// The place is the run's, worked out from its id on each system; it is never written
    /// down as a path or a key.
    RemoveHook {
        /// The run whose resume it is.
        run_id: RunId,
    },
    /// Remove the firewall rule Fire added for an engine's program (spec F10, D-F10-68). It is
    /// undone through the helper, from its ledger: never from this record.
    RemoveFirewallRule {
        /// The rule's name, which Fire derives from the program
        /// (`fire_types::confine::firewall_rule_name`).
        name: String,
    },
    /// Remove a container image Fire pulled, which was not there before (spec F04,
    /// D-F04-87).
    RemoveImage {
        /// The image, by the id of its pin. Never a reference to a registry.
        image: KbRef,
    },
    /// Remove a container a step kept (spec F04, D-F04-87).
    RemoveContainer {
        /// The container's name, which Fire gave it.
        name: String,
    },
    /// Carry out the variant's own `rollback` steps, as the run's approved list holds them
    /// (spec F04, D-F04-88).
    Rollback {
        /// The recipe.
        recipe: KbRef,
        /// The variant whose `rollback` steps they are.
        variant: String,
    },
    /// Run the recipe that the knowledge base declares as the inverse.
    Recipe {
        /// The recipe.
        recipe: KbRef,
        /// Its variant, when it has more than one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variant: Option<String>,
    },
    /// The effect cannot be undone. Listed in the plan review and again in the undo report.
    Irreversible {
        /// Why.
        reason: String,
    },
}

impl UndoAction {
    /// Whether replay must skip this record.
    pub const fn is_irreversible(&self) -> bool {
        matches!(self, Self::Irreversible { .. })
    }
}

/// A file or a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PathKind {
    /// A file.
    File,
    /// A folder and everything in it.
    Dir,
}

/// What was there before an effect.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BeforeState {
    /// Whether the file or setting existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existed: Option<bool>,
    /// SHA-256 of the previous file content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Where the previous content was copied; relative to the state root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<String>,
    /// The previous value of a setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// The previous version of a driver or package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

// ── What an undo did ────────────────────────────────────────────────────────

/// What an undo did: the document `fire undo --json` prints, and the `result` of an undo the
/// local API carried (spec F15, D-F15-20 and D-F15-40; spec F12, D-F12-62; spec F01, D-F01-42).
/// One type, so the command and the route print one document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UndoReport {
    /// Why the undo is not whole, when it is not: `UNDO_FAILED` when a record could not be
    /// applied, otherwise `UNDO_IRREVERSIBLE` when a record was left that the approved plan did
    /// not say would be. Absent: the undo is whole, and the command exits 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ActionCode>,
    /// The runs that were undone, newest first.
    pub runs: Vec<RunUndone>,
}

/// What an undo did to one run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RunUndone {
    /// The run.
    pub run_id: RunId,
    /// The undo records this undo applied, last effect first.
    pub undone: Vec<u64>,
    /// The records an earlier undo had applied.
    pub already_undone: Vec<u64>,
    /// What was kept on purpose, with the files that hold it.
    pub kept: Vec<UndoKept>,
    /// The records that can never be applied: every one, whether the plan said so before
    /// approval or not.
    pub irreversible: Vec<u64>,
    /// Of those, the ones the approved plan did **not** show as irreversible: what the undo left
    /// on the machine without the person having agreed to keep it (spec F15, D-F15-40).
    pub left: Vec<UndoLeft>,
    /// The instances this run had registered that no undo record named, and that were
    /// unregistered first.
    pub unregistered: Vec<ServiceId>,
    /// Where the undo stopped, when a record could not be applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<UndoStopped>,
}

/// A record an undo left that the approved plan did not say it would (spec F15, D-F15-40).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UndoLeft {
    /// The record.
    pub undo_ref: u64,
    /// The step that made the effect, when the record names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<StepRef>,
    /// Why it cannot be undone, as its record says.
    pub reason: String,
}

/// One effect an undo kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UndoKept {
    /// The record.
    pub undo_ref: u64,
    /// The artifact, when what was kept is a stored file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<KbRef>,
    /// The files that hold it, relative to the state root.
    pub files: Vec<String>,
}

/// The record an undo stopped at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UndoStopped {
    /// The record.
    pub undo_ref: u64,
    /// Why it could not be applied.
    pub reason: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn actions_are_tagged_by_op() {
        let remove = UndoAction::RemovePath {
            path: "engines/example/b1".to_owned(),
            kind: PathKind::Dir,
        };
        assert_eq!(
            serde_json::to_value(&remove).unwrap(),
            json!({ "op": "remove_path", "path": "engines/example/b1", "kind": "dir" })
        );
        let irreversible: UndoAction =
            serde_json::from_value(json!({ "op": "irreversible", "reason": "no uninstaller" }))
                .unwrap();
        assert!(irreversible.is_irreversible());
        assert!(!remove.is_irreversible());
    }

    #[test]
    fn a_record_round_trips_with_its_before_state() {
        let source = json!({
            "seq": 17,
            "at": "2026-11-12T10:04:09.000Z",
            "run_id": "run_01JD3W5N8Q0000000000000002",
            "journal_seq": 41,
            "safety": "S2",
            "action": { "op": "restore_setting", "setting": "user_env", "key": "EXAMPLE_HOME" },
            "before": { "existed": true, "value": "previous" }
        });
        let record: UndoRecord = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(record.before.as_ref().unwrap().existed, Some(true));
        assert_eq!(serde_json::to_value(&record).unwrap(), source);
    }

    #[test]
    fn the_inverses_of_m4_round_trips_and_name_no_path_outside_the_root() {
        for source in [
            json!({ "op": "remove_link", "path": "engines/example/models/model.bin" }),
            json!({ "op": "remove_hook", "run_id": "run_01JD3W5N8Q0000000000000002" }),
            json!({ "op": "remove_image", "image": "example.image" }),
            json!({ "op": "remove_container", "name": "ever-fire-example" }),
            json!({ "op": "rollback", "recipe": "driver.example/install", "variant": "any" }),
        ] {
            let action: UndoAction = serde_json::from_value(source.clone()).unwrap();
            assert!(!action.is_irreversible());
            assert_eq!(serde_json::to_value(&action).unwrap(), source);
        }
        // A hook is named by its run, never by where it is.
        assert!(
            serde_json::from_value::<UndoAction>(
                json!({ "op": "remove_hook", "path": "~/autostart/x.desktop" })
            )
            .is_err()
        );
    }

    #[test]
    fn remove_artifact_round_trips() {
        let source = json!({ "op": "remove_artifact", "artifact": "example-9b.q4" });
        let action: UndoAction = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(
            action,
            UndoAction::RemoveArtifact {
                artifact: KbRef::from("example-9b.q4")
            }
        );
        assert!(!action.is_irreversible());
        assert_eq!(serde_json::to_value(&action).unwrap(), source);
        // An artifact is named, never located: a record with a path in its place is refused.
        assert!(
            serde_json::from_value::<UndoAction>(
                json!({ "op": "remove_artifact", "path": "models/x" })
            )
            .is_err()
        );
    }

    #[test]
    fn the_removal_of_a_builds_folder_names_the_build_and_the_folders_id() {
        let id = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        let source = json!({
            "op": "remove_model_folder", "artifact": "example-9b.weights", "folder": id
        });
        let action: UndoAction = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(
            action,
            UndoAction::RemoveModelFolder {
                artifact: KbRef::from("example-9b.weights"),
                folder: id.parse().unwrap(),
            }
        );
        assert!(!action.is_irreversible());
        assert_eq!(serde_json::to_value(&action).unwrap(), source);
        // A folder is named by its id, never located; and it is not a stored file's removal.
        for refused in [
            json!({ "op": "remove_model_folder", "artifact": "example-9b.weights" }),
            json!({
                "op": "remove_model_folder", "artifact": "example-9b.weights",
                "folder": "store/folders/x"
            }),
        ] {
            assert!(
                serde_json::from_value::<UndoAction>(refused.clone()).is_err(),
                "{refused}"
            );
        }
        assert_ne!(
            action,
            UndoAction::RemoveArtifact {
                artifact: KbRef::from("example-9b.weights")
            }
        );
    }

    #[test]
    fn a_service_inverse_names_an_instance_and_never_a_definition() {
        let source = json!({
            "op": "service", "operation": "unregister",
            "service": "svc_01JD3W5N8Q0000000000000009"
        });
        let action: UndoAction = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(serde_json::to_value(&action).unwrap(), source);
        // A definition's slug is not an instance, and an operation outside the list is refused.
        assert!(
            serde_json::from_value::<UndoAction>(
                json!({ "op": "service", "operation": "stop", "service": "example-server" })
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<UndoAction>(json!({
                "op": "service", "operation": "pause",
                "service": "svc_01JD3W5N8Q0000000000000009"
            }))
            .is_err()
        );
    }

    #[test]
    fn an_unknown_action_is_refused() {
        assert!(
            serde_json::from_value::<UndoAction>(json!({ "op": "shell", "cmd": "x" })).is_err()
        );
    }

    /// D-F01-42: the report reads back as it was written, and says nothing it does not have.
    #[test]
    fn an_undo_report_round_trips_and_leaves_out_what_is_absent() {
        let report = UndoReport {
            reason: Some(ActionCode::UndoIrreversible),
            runs: vec![RunUndone {
                run_id: "run_01JD3W5N8Q0000000000000002".parse().unwrap(),
                undone: vec![3, 2],
                already_undone: Vec::new(),
                kept: vec![UndoKept {
                    undo_ref: 1,
                    artifact: None,
                    files: vec!["store/x".to_owned()],
                }],
                irreversible: vec![4],
                left: vec![UndoLeft {
                    undo_ref: 4,
                    step: None,
                    reason: "an installer with no way back".to_owned(),
                }],
                unregistered: Vec::new(),
                failed: None,
            }],
        };
        let value = serde_json::to_value(&report).unwrap();
        assert_eq!(value["reason"], "UNDO_IRREVERSIBLE");
        assert!(value["runs"][0].get("failed").is_none());
        assert!(value["runs"][0]["kept"][0].get("artifact").is_none());
        assert!(value["runs"][0]["left"][0].get("step").is_none());
        let back: UndoReport = serde_json::from_value(value).unwrap();
        assert_eq!(back, report);
        let whole = serde_json::to_value(UndoReport {
            reason: None,
            runs: Vec::new(),
        })
        .unwrap();
        assert_eq!(whole, json!({ "runs": [] }));
    }
}
