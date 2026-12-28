// SPDX-License-Identifier: Apache-2.0
//! The kinds that change the machine for every user, carried out through `fire-helper`
//! (spec F04, D-F04-74, D-F04-80 … D-F04-83).
//!
//! The order of D-F04-21 holds: the `step` line; what the action would change, read now as
//! the user, into the undo record; the ownership line; the request file, then the helper —
//! behind the system's own prompt — whose ledger says how the effect ended; the `result`
//! line. The executor believes the ledger's last word and nothing the helper printed.
//!
//! An undo record of class S3 or S4 is undone through the helper too: the request the effect
//! was asked with is read back, asked again as an inverse, and the helper undoes what its own
//! ledger says it did — never what the record says.

use std::collections::BTreeMap;

use fire_state::{RelPath, Scrub};
use fire_types::action::{Action, ActionBody, Binding};
use fire_types::helper::{HELPER_PROTOCOL, HelperOp, HelperRequest, LedgerEvent};
use fire_types::undo::{BeforeState, UndoAction};
use fire_types::{ActionCode, KbRef, OwnedKind, OwnershipChange, RunId};
use serde_json::{Value, json};

use crate::effects::{Elevated, Elevation};
use crate::finding::word;

/// Where the request of an elevated action is written: `runs/<run_id>/helper/<seq>.json`.
pub(crate) fn request_path(run: RunId, journal_seq: u64, inverse: bool) -> String {
    let suffix = if inverse { ".inverse" } else { "" };
    format!("runs/{run}/helper/{journal_seq}{suffix}.json")
}

/// The inverse the undo record of an elevated action names, and what the ownership line
/// says it creates or changes. `None`: the kind has no inverse Fire derives, and the record
/// says so (`irreversible`).
pub(crate) fn planned(body: &ActionBody) -> (UndoAction, (OwnedKind, String, OwnershipChange)) {
    match body {
        ActionBody::Pkg { manager, packages } => {
            let names: Vec<String> = packages
                .iter()
                .map(|package| package.name.clone())
                .collect();
            (
                UndoAction::RemovePackages {
                    manager: word(manager),
                    packages: names.clone(),
                },
                (
                    OwnedKind::Package,
                    format!("{}:{}", word(manager), names.join(",")),
                    OwnershipChange::Created,
                ),
            )
        }
        ActionBody::OsSetting { setting, key, .. } => (
            UndoAction::RestoreSetting {
                setting: word(setting),
                key: key.clone(),
            },
            (
                OwnedKind::Setting,
                format!("{}:{key}", word(setting)),
                OwnershipChange::Changed,
            ),
        ),
        ActionBody::Installer { pin, .. } => {
            let inverse = if matches!(pin.format.as_deref(), Some("deb" | "rpm")) {
                UndoAction::RemovePackages {
                    manager: pin.format.clone().unwrap_or_default(),
                    packages: vec![pin.id.clone()],
                }
            } else {
                UndoAction::Irreversible {
                    reason: "an installer whose variant declares no steps to undo it".to_owned(),
                }
            };
            (
                inverse,
                (OwnedKind::Package, pin.id.clone(), OwnershipChange::Created),
            )
        }
        // A rule Fire added for an engine's program (spec F10, D-F10-68).
        ActionBody::Firewall { program } => {
            let name = fire_types::confine::firewall_rule_name(program);
            (
                UndoAction::RemoveFirewallRule { name: name.clone() },
                (
                    OwnedKind::Setting,
                    format!("firewall:{name}"),
                    OwnershipChange::Created,
                ),
            )
        }
        _ => (
            UndoAction::Irreversible {
                reason: "not an action the helper carries out".to_owned(),
            },
            (OwnedKind::Setting, String::new(), OwnershipChange::Changed),
        ),
    }
}

/// Whether what `before` says is already what the action would make: then nothing is asked
/// of anybody, and nothing is recorded (D-F04-23).
pub(crate) fn in_place(body: &ActionBody, before: Option<&BeforeState>) -> bool {
    let Some(before) = before else {
        return false;
    };
    match body {
        ActionBody::Pkg { packages, .. } => before
            .value
            .as_ref()
            .and_then(Value::as_object)
            .is_some_and(|installed| {
                packages.iter().all(|package| {
                    installed.get(&package.name).and_then(Value::as_str)
                        == Some(package.version.as_str())
                })
            }),
        ActionBody::OsSetting {
            value: Some(value), ..
        } => before.existed == Some(true) && before.value.as_ref() == Some(&json!(value)),
        // Lingering that is on already (D-F04-142); a rule of Fire's name that is there: one
        // program has one rule, whichever run added it.
        ActionBody::OsSetting {
            setting: fire_types::recipe::OsSetting::Lingering,
            ..
        }
        | ActionBody::Firewall { .. } => before.existed == Some(true),
        _ => false,
    }
}

/// The request for one action, as the helper is handed it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn request(
    state_root: &std::path::Path,
    run: RunId,
    journal_seq: u64,
    action: &Action,
    release: u64,
    bindings: &[Binding],
    artifacts: BTreeMap<String, String>,
    before: Option<BeforeState>,
) -> HelperRequest {
    HelperRequest {
        protocol: HELPER_PROTOCOL,
        op: if matches!(action.body(), ActionBody::Reboot { .. }) {
            HelperOp::Restart
        } else {
            HelperOp::Apply
        },
        state_root: state_root.to_string_lossy().into_owned(),
        run_id: run,
        journal_seq,
        n: action.n(),
        release,
        step: action.step().clone(),
        bindings: bindings.to_vec(),
        artifacts,
        action_sha256: crate::digest(std::slice::from_ref(action)),
        before,
        program: match action.body() {
            ActionBody::Firewall { program } => Some(program.clone()),
            _ => None,
        },
    }
}

/// What the helper's answer means for the action: `Ok` with the result's outputs, or the
/// code, the detail, and whether anything of the effect may have happened.
pub(crate) fn outcome(
    elevated: Elevated,
) -> Result<serde_json::Map<String, Value>, (ActionCode, String, bool)> {
    match elevated {
        Elevated::Ended {
            line: LedgerEvent::Done,
            detail,
            ..
        } => {
            let mut outputs = serde_json::Map::new();
            outputs.insert("through".to_owned(), json!("helper"));
            if let Some(detail) = detail {
                outputs.insert("helper".to_owned(), json!(detail));
            }
            Ok(outputs)
        }
        Elevated::Ended {
            line: LedgerEvent::Refused,
            code,
            detail,
        } => Err((
            code.unwrap_or(ActionCode::CheckFailed),
            detail.unwrap_or_default(),
            false,
        )),
        Elevated::Ended { code, detail, .. } => Err((
            code.unwrap_or(ActionCode::ExitUnexpected),
            detail.unwrap_or_default(),
            true,
        )),
        Elevated::Declined => Err((
            ActionCode::ElevationDeclined,
            "the system's prompt for an administrator was declined".to_owned(),
            false,
        )),
        Elevated::Unavailable(why) => Err((ActionCode::ElevationUnavailable, why, false)),
    }
}

/// The ids the request names for the stored files an action runs.
pub(crate) fn pins_of(body: &ActionBody) -> Vec<KbRef> {
    match body {
        ActionBody::Installer { pin, .. } => vec![KbRef::from(pin.id.as_str())],
        _ => Vec::new(),
    }
}

/// Writes a request where the run keeps it.
pub(crate) fn write_request(
    dir: &fire_state::StateDir,
    lock: &fire_state::StateLock,
    relative: &str,
    request: &HelperRequest,
) -> Result<std::path::PathBuf, String> {
    let path = RelPath::new(relative).map_err(|error| error.to_string())?;
    if let Some((folder, _)) = relative.rsplit_once('/') {
        let folder = RelPath::new(folder).map_err(|error| error.to_string())?;
        dir.ensure_dir(lock, &folder)
            .map_err(|error| error.to_string())?;
    }
    dir.write_json(lock, &path, request, Scrub::Secrets)
        .map_err(|error| error.to_string())?;
    Ok(path.under(dir.root()))
}

/// Undoes one record of class S3 or S4 through the helper: the request its effect was asked
/// with, asked again as an inverse. A record whose request was never written asked nothing
/// of the helper, and there is nothing to undo.
pub(crate) fn inverse(
    dir: &fire_state::StateDir,
    lock: &fire_state::StateLock,
    elevation: Option<&dyn Elevation>,
    run: RunId,
    journal_seq: u64,
) -> Result<(), String> {
    let asked = request_path(run, journal_seq, false);
    let Ok(path) = RelPath::new(&asked) else {
        return Err("the request's place is not one under the state root".to_owned());
    };
    let Ok(bytes) = std::fs::read(path.under(dir.root())) else {
        return Ok(());
    };
    let mut request: HelperRequest = serde_json::from_slice(&bytes)
        .map_err(|error| format!("the request does not read: {error}"))?;
    request.op = HelperOp::Inverse;
    let Some(elevation) = elevation else {
        return Err("it needs `fire-helper`, which this undo was not given".to_owned());
    };
    let written = write_request(dir, lock, &request_path(run, journal_seq, true), &request)?;
    // An undo is an operation, not a run's events: how the person is asked is not written down
    // (D-F04-148).
    match elevation.ask(&written, run, journal_seq, &mut |_| Ok(())) {
        Elevated::Ended {
            line: LedgerEvent::Undone,
            ..
        } => Ok(()),
        Elevated::Ended { detail, .. } => {
            Err(detail.unwrap_or_else(|| "the helper did not undo it".to_owned()))
        }
        Elevated::Declined => {
            Err("the system's prompt for an administrator was declined".to_owned())
        }
        Elevated::Unavailable(why) => Err(why),
    }
}

/// Asks the helper to restart the machine for the `reboot` action the run waits on (spec F04,
/// D-F04-112): its request, with `op: restart`, is written beside the action's own step as
/// `runs/<run_id>/helper/<journal_seq>.restart.json`, and the helper checks it as it checks an
/// `apply`. The run has already written that it waits, so a restart that is refused or does
/// not come changes nothing of it. `Err`: why the helper did not restart it.
#[allow(clippy::too_many_arguments)]
pub fn restart(
    dir: &fire_state::StateDir,
    lock: &fire_state::StateLock,
    run: RunId,
    history: &super::History,
    action: &Action,
    release: u64,
    bindings: &[Binding],
    through: &dyn Elevation,
) -> Result<(), String> {
    if !matches!(action.body(), ActionBody::Reboot { .. }) {
        return Err("only a `reboot` step of the plan is restarted for".to_owned());
    }
    let step = history
        .journal
        .iter()
        .rev()
        .find(|line| {
            line.kind == fire_types::JournalKind::Step
                && line
                    .outputs
                    .get(super::recorder::ACTION)
                    .and_then(Value::as_u64)
                    == Some(u64::from(action.n()))
        })
        .map(|line| line.seq)
        .ok_or("the run has not carried the restart's step out")?;
    let asked = request(
        dir.root(),
        run,
        step,
        action,
        release,
        bindings,
        BTreeMap::new(),
        None,
    );
    let written = write_request(
        dir,
        lock,
        &format!("runs/{run}/helper/{step}.restart.json"),
        &asked,
    )?;
    // The person asked for the restart where they were told where the prompt comes from
    // (D-F04-148): nothing more is written down.
    match through.ask(&written, run, step, &mut |_| Ok(())) {
        Elevated::Ended {
            line: LedgerEvent::Done,
            ..
        } => Ok(()),
        Elevated::Ended { code, detail, .. } => Err(format!(
            "the helper did not restart the computer ({}): {}",
            code.map_or("refused", ActionCode::as_str),
            detail.unwrap_or_default()
        )),
        Elevated::Declined => Err("the prompt for an administrator was declined".to_owned()),
        Elevated::Unavailable(why) => Err(why),
    }
}
