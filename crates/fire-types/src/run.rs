// SPDX-License-Identifier: Apache-2.0
//! The run record (`runs/<run_id>/run.json`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::kb::Sha256Hex;
use crate::{
    Intent, MachineId, Object, RebootPolicy, RiskySteps, RunId, RunKind, RunState, RunStatus,
    Timestamp,
};

/// `run.json`: one run and where it stands. Rewritten atomically on every state change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunRecord {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The run's id; also the name of its folder.
    pub run_id: RunId,
    /// The machine the run belongs to.
    pub machine_id: MachineId,
    /// Why the run exists.
    pub kind: RunKind,
    /// The state of the state machine.
    pub state: RunState,
    /// The status as the local API shows it.
    pub status: RunStatus,
    /// The intent of the run, once chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<Intent>,
    /// The slots the run sets up (text, embeddings, …), as the knowledge base names them.
    #[serde(default)]
    pub slots: Vec<String>,
    /// Constraints the user set (disk budget, no driver changes, …). Owned by spec F09.
    #[serde(default)]
    pub constraints: Object,
    /// The brain that runs this run. Owned by spec F07.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain: Option<Object>,
    /// The policy in force for this run.
    #[serde(default)]
    pub policy: RunPolicy,
    /// A caller's key: creating a run twice with the same key returns the first run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    /// The SHA-256 of the canonical JSON of the request that created the run, kept beside its
    /// `idempotency_key` (spec F12, D-F12-61; spec F01, D-F01-41): a second request with the same
    /// key is answered with this run only when its digest is this one. Absent for a run no request
    /// with a key created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_sha256: Option<Sha256Hex>,
    /// When the run was created.
    pub created: Timestamp,
    /// When the record was last written.
    pub updated: Timestamp,
    /// When work started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<Timestamp>,
    /// When the run reached a final state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<Timestamp>,
    /// How many times the plan was replaced; `0` while there is no plan.
    #[serde(default)]
    pub plan_revision: u32,
}

impl RunRecord {
    /// A new run that has not started, stamped with the current time.
    pub fn new(machine_id: MachineId, kind: RunKind, state: RunState) -> Self {
        let now = Timestamp::now();
        Self {
            schema_version: crate::SCHEMA_VERSION,
            run_id: RunId::generate(),
            machine_id,
            kind,
            state,
            status: RunStatus::NotStarted,
            intent: None,
            slots: Vec::new(),
            constraints: Object::new(),
            brain: None,
            policy: RunPolicy::default(),
            idempotency_key: None,
            request_sha256: None,
            created: now,
            updated: now,
            started: None,
            finished: None,
            plan_revision: 0,
        }
    }
}

/// The policy a run was started with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RunPolicy {
    /// Steps of class S3 and S4.
    #[serde(default)]
    pub risky_steps: RiskySteps,
    /// Reboots.
    #[serde(default)]
    pub reboot: RebootPolicy,
    /// The attachment whose policy the run was started under (spec F19, D-F19-4). Absent: the
    /// person's settings alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<crate::AttachmentId>,
    /// That attachment's revision when the run started: a later change applies to the next run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    /// The licences the policy accepted for this run (D-F19-13). Absent: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licences: Option<crate::attachment::LicencePolicy>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_ignores_unknown_fields() {
        let run = RunRecord::new(MachineId::generate(), RunKind::Setup, RunState::Welcome);
        let mut value = serde_json::to_value(&run).unwrap();
        assert_eq!(value["state"], "WELCOME");
        assert_eq!(value["status"], "not_started");
        value["added_later"] = serde_json::json!(true);
        let back: RunRecord = serde_json::from_value(value).unwrap();
        assert_eq!(back, run);
    }

    /// D-F01-41: a run made before the digest existed reads, and one made with it keeps it.
    #[test]
    fn the_request_digest_is_optional_and_kept() {
        let mut run = RunRecord::new(MachineId::generate(), RunKind::Setup, RunState::Welcome);
        let value = serde_json::to_value(&run).unwrap();
        assert!(value.get("request_sha256").is_none());
        run.idempotency_key = Some("setup-2026-11-16-0001".to_owned());
        run.request_sha256 = Some("ab".repeat(32).parse().unwrap());
        let value = serde_json::to_value(&run).unwrap();
        assert_eq!(value["request_sha256"], "ab".repeat(32));
        let back: RunRecord = serde_json::from_value(value).unwrap();
        assert_eq!(back, run);
    }
}
