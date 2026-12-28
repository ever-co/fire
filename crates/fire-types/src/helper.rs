// SPDX-License-Identifier: Apache-2.0
//! What `fire` hands `fire-helper`, and what the helper writes down (spec F04, D-F04-74).
//!
//! A [`HelperRequest`] is a **claim**: the helper believes none of it until its own checks have
//! held (spec F04, D-F04-75), so the type is closed and reads nothing it does not name. A
//! [`LedgerLine`] is one line of `helper/ledger.jsonl` under the system root, written by the
//! helper alone: what it did, and what it read before it did it. An elevated inverse trusts
//! that line and not the undo record a user's file holds.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::action::{ActionCode, Binding};
use crate::kb::Sha256Hex;
use crate::recipe::Package;
use crate::undo::BeforeState;
use crate::{RunId, SafetyClass, StepRef, Timestamp};

/// The protocol a request states. A helper refuses a request of another.
pub const HELPER_PROTOCOL: u32 = 1;

/// The file a helper's ledger is, under the system root's `helper/` folder (spec F01,
/// D-F01-32).
pub const LEDGER_FILE: &str = "helper/ledger.jsonl";

/// What a request asks of the helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HelperOp {
    /// Carry out one elevated action.
    Apply,
    /// Undo what the ledger says the helper did for this key.
    Inverse,
    /// Restart the machine, for a `reboot` step (spec F04, D-F04-84).
    Restart,
}

/// How the person is asked for an administrator when the helper is started (spec F04,
/// D-F04-148; F12, D-F12-64 and D-F12-69). The launcher says it before it starts the program
/// that asks, so a view can tell the person where to look. Fire never sees a password either
/// way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ElevationPrompt {
    /// A dialog of the operating system: the elevation prompt on Windows, the session's
    /// authentication agent on Linux.
    System,
    /// The terminal the process that carries the run was started from: `sudo` on Linux and
    /// macOS.
    Terminal,
}

impl ElevationPrompt {
    /// The word as it is written.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Terminal => "terminal",
        }
    }
}

/// One request: one action, written by Fire to `runs/<run_id>/helper/<journal_seq>.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HelperRequest {
    /// [`HELPER_PROTOCOL`].
    pub protocol: u32,
    /// What is asked.
    pub op: HelperOp,
    /// The absolute path of the state root the run belongs to.
    pub state_root: String,
    /// The run.
    pub run_id: RunId,
    /// The number of the action's `step` line: with `run_id`, the key of everything the helper
    /// writes about this effect.
    pub journal_seq: u64,
    /// The action's position in the run's approved list, from 1.
    pub n: u32,
    /// The number of the release under `kb/releases/` the action was resolved from.
    pub release: u64,
    /// The step, as the journal names it: recipe, variant, phase, position, id, kind.
    pub step: StepRef,
    /// The values of the recipe's parameters, by name. Empty: the step reads none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<Binding>,
    /// For each pin the action uses, by its id: the stored file's path, relative to the state
    /// root, with forward slashes. Empty: the action uses none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub artifacts: BTreeMap<String, String>,
    /// The SHA-256 of the canonical JSON of Fire's own resolution of this one action. The
    /// helper resolves it again and compares.
    pub action_sha256: Sha256Hex,
    /// What Fire read before asking and wrote into the undo record. Absent: the action's kind
    /// records no before-state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<BeforeState>,
    /// For the built-in `os/firewall` (spec F10, D-F10-68): the engine's program, relative to
    /// the state root, with forward slashes. Absent for every other action.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

/// What one ledger line says happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LedgerEvent {
    /// A check failed; nothing was changed.
    Refused,
    /// Every check held, and the effect is about to begin.
    Intent,
    /// The effect is complete.
    Done,
    /// The effect began and did not complete.
    Failed,
    /// The effect was undone.
    Undone,
    /// The inverse began and did not complete.
    UndoFailed,
}

/// One line of the helper's ledger.
///
/// Fire's own record, so a reader ignores a field it does not know (spec F01, D-F01-6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LedgerLine {
    /// Position in the ledger, from 1.
    pub seq: u64,
    /// When the line was written.
    pub at: Timestamp,
    /// The account that asked, as the system names it: a user number, or an account's
    /// security identifier on Windows.
    pub user: String,
    /// The state root the request named.
    pub root: String,
    /// The run.
    pub run_id: RunId,
    /// The number of the action's `step` line.
    pub journal_seq: u64,
    /// What was asked.
    pub op: HelperOp,
    /// What happened.
    pub line: LedgerEvent,
    /// The step, as the request named it.
    pub step: StepRef,
    /// The class the helper computed for the step. Absent: the helper refused before it knew.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<SafetyClass>,
    /// What the helper itself read before the effect. Absent: the kind records none, or the
    /// line is a refusal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<BeforeState>,
    /// What an install added — every package that was not there before and is after,
    /// dependencies included — which is what its inverse removes. Empty: nothing was added,
    /// or the kind adds no package.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub appeared: Vec<Package>,
    /// Why it was refused or failed. Absent: it was not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<ActionCode>,
    /// The detail, in a sentence. Absent: the code says it all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request() -> serde_json::Value {
        json!({
            "protocol": 1,
            "op": "apply",
            "state_root": "/home/someone/.local/share/ever-fire",
            "run_id": "run_01JD3W5N8Q0000000000000002",
            "journal_seq": 7,
            "n": 3,
            "release": 66,
            "step": {
                "recipe": "driver.example/install", "variant": "debian", "n": 1,
                "kind": "pkg", "id": "packages", "phase": "steps"
            },
            "action_sha256": "0000000000000000000000000000000000000000000000000000000000000000",
            "before": { "existed": false }
        })
    }

    #[test]
    fn a_request_is_closed_and_round_trips() {
        let read: HelperRequest = serde_json::from_value(request()).unwrap();
        assert_eq!(read.op, HelperOp::Apply);
        assert!(read.bindings.is_empty() && read.artifacts.is_empty());
        assert_eq!(serde_json::to_value(&read).unwrap(), request());
        // A request is a claim the helper checks: a field it does not name is refused, and so
        // is an operation outside the list.
        let mut more = request();
        more["command"] = json!("anything");
        assert!(serde_json::from_value::<HelperRequest>(more).is_err());
        let mut other = request();
        other["op"] = json!("shell");
        assert!(serde_json::from_value::<HelperRequest>(other).is_err());
    }

    #[test]
    fn a_ledger_line_reads_what_it_does_not_know_and_says_what_was_added() {
        let source = json!({
            "seq": 3, "at": "2026-11-15T10:04:09.000Z", "user": "1000",
            "root": "/home/someone/.local/share/ever-fire",
            "run_id": "run_01JD3W5N8Q0000000000000002", "journal_seq": 7,
            "op": "apply", "line": "done",
            "step": {
                "recipe": "driver.example/install", "variant": "debian", "n": 1,
                "kind": "pkg", "id": "packages", "phase": "steps"
            },
            "class": "S3",
            "appeared": [{ "name": "example-runtime", "version": "1.2-1" }]
        });
        let line: LedgerLine = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(line.line, LedgerEvent::Done);
        assert_eq!(line.appeared[0].name, "example-runtime");
        assert_eq!(serde_json::to_value(&line).unwrap(), source);
        let mut newer = source;
        newer["written_by_a_newer_helper"] = json!(true);
        assert!(serde_json::from_value::<LedgerLine>(newer).is_ok());
    }
}
