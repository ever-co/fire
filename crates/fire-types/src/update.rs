// SPDX-License-Identifier: Apache-2.0
//! How Fire is installed, registered and updated (spec F17 §9): the install manifest
//! `install.json`, the per-user service's registration, the records under `update/`, and the
//! update document of the local API.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ArtifactKind, Channel, InstallScope, ServiceId, Timestamp, UpdateMode};

/// `install.json`: how the program files of this install were placed (spec F17, D-F17-29).
///
/// Not the state root's install record (`fire.json`, [`crate::InstallRecord`]): this one
/// describes the program files, and is always called the install manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InstallManifest {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// How the install was made.
    pub method: InstallMethod,
    /// For one person, or for the machine.
    pub scope: InstallScope,
    /// The channel the release came from.
    pub channel: Channel,
    /// The version installed.
    pub version: String,
    /// The release's sequence.
    pub sequence: u64,
    /// How the release's documents were trusted when it was installed.
    pub trust: ReleaseTrust,
    /// When it was installed, or last updated.
    pub installed_at: Timestamp,
    /// The folder the programs are in, absolute.
    pub dir: String,
    /// The programs placed, relative to `dir`.
    pub files: Vec<InstalledFile>,
    /// The helper, when one was placed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper: Option<InstalledHelper>,
    /// The per-user service, when one was registered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<InstalledService>,
    /// Fields written by a newer Fire; kept when the file is rewritten.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// How an install was made (D-F17-29).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstallMethod {
    /// The one-line installers, or the installer inside a package.
    Script,
    /// A desktop bundle: the Windows installer, the `.app`, the `AppImage`.
    Desktop,
    /// A `.deb` or `.rpm`: the package manager owns the files.
    Package,
    /// Anything else: a program copied by hand, a build from source.
    Unmanaged,
}

impl InstallMethod {
    /// The method as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Script => "script",
            Self::Desktop => "desktop",
            Self::Package => "package",
            Self::Unmanaged => "unmanaged",
        }
    }
}

/// How a release's documents were trusted (D-F17-26).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseTrust {
    /// Signed by a key compiled into this build and trusted for the channel.
    Verified,
    /// Signed by a key given with `--update-keys`.
    Development,
    /// Accepted without a valid signature, with `--unsigned`.
    Unsigned,
}

impl ReleaseTrust {
    /// The trust as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Development => "development",
            Self::Unsigned => "unsigned",
        }
    }
}

/// One program of an install.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InstalledFile {
    /// Which program.
    pub kind: ArtifactKind,
    /// Its path, relative to the install's folder.
    pub path: String,
    /// Its SHA-256, 64 lower-case hexadecimal characters.
    pub sha256: String,
}

/// The helper, where it was placed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InstalledHelper {
    /// Its absolute path.
    pub path: String,
    /// Its SHA-256.
    pub sha256: String,
}

/// The per-user service, as it was registered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InstalledService {
    /// Which service manager.
    pub kind: ServiceKind,
    /// Its name there.
    pub name: String,
}

/// The service manager a service is registered with: the per-user service (D-F17-34), or the
/// system service of system scope (D-F17-67, D-F17-68).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ServiceKind {
    /// A systemd user unit (Linux).
    SystemdUser,
    /// A launchd agent (macOS).
    LaunchdAgent,
    /// A scheduled task at the person's sign-in (Windows).
    ScheduledTask,
    /// A systemd system unit, run as root from boot (Linux, system scope).
    SystemdSystem,
    /// A launchd daemon, run as root from boot (macOS, system scope).
    LaunchdDaemon,
    /// A Windows service, run as `LocalSystem` from boot (Windows, system scope).
    WindowsService,
}

impl ServiceKind {
    /// The kind as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SystemdUser => "systemd_user",
            Self::LaunchdAgent => "launchd_agent",
            Self::ScheduledTask => "scheduled_task",
            Self::SystemdSystem => "systemd_system",
            Self::LaunchdDaemon => "launchd_daemon",
            Self::WindowsService => "windows_service",
        }
    }

    /// Whether this is a system service, registered for the whole machine (D-F17-67).
    pub const fn system(self) -> bool {
        matches!(
            self,
            Self::SystemdSystem | Self::LaunchdDaemon | Self::WindowsService
        )
    }
}

/// What `fire service status --json` prints (spec F17, D-F17-35; F16's `AR-F15-F16-2`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServiceRegistration {
    /// Whether the service is registered with the service manager.
    pub registered: bool,
    /// Which service manager.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ServiceKind>,
    /// Its name there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether its process runs now.
    pub running: bool,
    /// Its process, while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// Since when it runs, where the service manager says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Timestamp>,
    /// The code its process last exited with, where the service manager says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_exit: Option<i32>,
    /// Linux only: whether the service keeps running after the person signs out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linger: Option<bool>,
    /// Why the server it starts cannot run, as its log's last line says: the code (3, 5 or 6)
    /// and the sentence (D-F17-34).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `update/trust.json`: the highest sequence verified per channel (D-F17-37, D-F17-45).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TrustFloors {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// Per channel, the highest sequence whose documents passed checks 1 to 4.
    #[serde(default)]
    pub floors: BTreeMap<Channel, u64>,
}

impl TrustFloors {
    /// The floor of a channel: 0 when nothing was verified on it.
    pub fn floor(&self, channel: Channel) -> u64 {
        self.floors.get(&channel).copied().unwrap_or(0)
    }
}

/// `update/available.json`: the newest release verified, and what applies to it (D-F17-45).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AvailableRelease {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The channel it is on.
    pub channel: Channel,
    /// Its sequence.
    pub sequence: u64,
    /// Its version.
    pub version: String,
    /// The layout it writes.
    pub layout_version: u32,
    /// How its documents were trusted.
    pub trust: ReleaseTrust,
    /// When it was verified.
    pub checked_at: Timestamp,
    /// What applies to it here.
    pub applies: UpdateApplies,
    /// Why, when it is a notice or refused: a reason code of spec F17 §9.6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What applies to an available release (D-F17-38).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UpdateApplies {
    /// The person decides: nothing is downloaded until they apply it.
    Ask,
    /// It is applied without asking (`auto_patch`).
    Auto,
    /// This install cannot update itself: the status says so and gives the command.
    Notice,
    /// It was refused.
    Refused,
}

/// One line of `update/history.jsonl`: one attempt (D-F17-45).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UpdateHistoryLine {
    /// When it ended.
    pub at: Timestamp,
    /// The version running before.
    pub from: String,
    /// The version tried.
    pub to: String,
    /// The release's sequence.
    pub sequence: u64,
    /// The channel.
    pub channel: Channel,
    /// How its documents were trusted.
    pub trust: ReleaseTrust,
    /// How the install was made.
    pub method: InstallMethod,
    /// How it ended.
    pub outcome: UpdateOutcome,
    /// Why, when it did not commit: a reason code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// How an update attempt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UpdateOutcome {
    /// The new release serves and is kept.
    Committed,
    /// The new release failed its health check and the one before serves again.
    RolledBack,
    /// The new release failed and so did the one before.
    RollbackFailed,
    /// The release was refused before anything changed.
    Refused,
    /// The staged program failed its preflight; nothing changed.
    PreflightFailed,
    /// The attempt was cancelled before the swap.
    Cancelled,
}

/// `update/check.json`: when the last check ended, the digest of the pointer it read, and why
/// it failed when it did (spec F17, D-F17-36, D-F17-37 and D-F17-52). A document refused for a
/// pointer is not fetched again until the pointer changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CheckRecord {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// When the check ended.
    pub at: Timestamp,
    /// The SHA-256 of the `latest.json` it read, when it read one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer_sha256: Option<String>,
    /// Why it failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<UpdateFailure>,
}

/// `update/watch.json`: what the watchdog of a probation needs (D-F17-41).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WatchState {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The sequence on probation.
    pub sequence: u64,
    /// The channel it came from.
    pub channel: Channel,
    /// The version that ran before.
    pub from: String,
    /// The version on probation.
    pub to: String,
    /// How its documents were trusted.
    pub trust: ReleaseTrust,
    /// When the swap was done.
    pub started: Timestamp,
    /// When the probation ends: not healthy by then is a rollback.
    pub deadline: Timestamp,
    /// The services that were `ready` before the swap, each of which must be again.
    #[serde(default)]
    pub ready: Vec<ServiceId>,
    /// Whether the root's top-level documents were copied for a rollback (D-F17-42).
    #[serde(default)]
    pub root_kept: bool,
}

/// `GET /fire/v1/update`: what an update stands at (spec F17, D-F17-46; F14's `AR-F12-F14-9`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UpdateStatus {
    /// Who applies a new release.
    pub mode: UpdateMode,
    /// The channel followed.
    pub channel: Channel,
    /// Whether the server checks by itself (`updates.check`).
    pub checks: bool,
    /// The release running now.
    pub running: RunningRelease,
    /// When the last check ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<Timestamp>,
    /// When the next check is due, when the server checks by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_check: Option<Timestamp>,
    /// Why the last check failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<UpdateFailure>,
    /// The newest release verified, and what applies to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available: Option<AvailableRelease>,
    /// An update being carried out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_progress: Option<UpdateProgress>,
    /// How the last attempt ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_outcome: Option<UpdateHistoryLine>,
    /// How this install was made, and whether it may update itself.
    pub install: InstallSummary,
    /// The helper, against this release's.
    pub helper: HelperSummary,
    /// What may be asked now, in this order: `check`, `apply`, `channel`.
    pub offers: Vec<UpdateOffer>,
}

/// The release running now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RunningRelease {
    /// Its version, as `fire --version` prints it.
    pub version: String,
    /// Its sequence, from the install manifest; absent without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u64>,
    /// How its documents were trusted, from the install manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<ReleaseTrust>,
}

/// Why a check or an update failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UpdateFailure {
    /// The reason code (spec F17 §9.6).
    pub reason: String,
    /// A sentence for a person.
    pub message: String,
    /// When.
    pub at: Timestamp,
}

/// An update being carried out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UpdateProgress {
    /// Where it stands.
    pub phase: UpdatePhase,
    /// The release.
    pub sequence: u64,
    /// When the probation ends, during one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<Timestamp>,
}

/// Where an update stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePhase {
    /// The files are being fetched.
    Downloading,
    /// The staged program is being run once.
    Preflight,
    /// The programs are being replaced.
    Swapping,
    /// The new release runs and is watched.
    Probation,
    /// The previous release is being put back.
    RollingBack,
    /// The programs were replaced and the server started by hand must be restarted.
    RestartNeeded,
}

/// How the install was made, and whether it may update itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InstallSummary {
    /// How it was made.
    pub method: InstallMethod,
    /// For one person, or for the machine.
    pub scope: InstallScope,
    /// Whether this process may write the install's folder: `false` is notices only.
    pub writable: bool,
    /// The install's folder, when there is a manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
}

/// The helper, against this release's (D-F17-44).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HelperSummary {
    /// Whether a helper is placed where Fire looks for it.
    pub placed: bool,
    /// The protocol it speaks, when it is placed and answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<u32>,
    /// Whether it is this release's: same digest, or at least the same protocol.
    pub current: bool,
}

/// What a person may ask of the update now.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum UpdateOffer {
    /// `POST /fire/v1/update/check`.
    Check,
    /// `POST /fire/v1/update/apply`.
    Apply,
    /// `POST /fire/v1/update/channel`.
    Channel,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_install_manifest_example_round_trips_and_keeps_what_it_does_not_know() {
        let source = json!({
            "schema_version": 1, "method": "script", "scope": "user", "channel": "edge",
            "version": "0.7.0-edge.1204", "sequence": 1204, "trust": "verified",
            "installed_at": "2026-11-16T10:00:00.000Z", "dir": "/home/you/.local/bin",
            "files": [ { "kind": "cli", "path": "fire", "sha256": "ab".repeat(32) } ],
            "helper": { "path": "/usr/libexec/ever-fire/fire-helper", "sha256": "cd".repeat(32) },
            "service": { "kind": "systemd_user", "name": "ever-fire.service" },
            "later": 1
        });
        let manifest: InstallManifest = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(manifest.method, InstallMethod::Script);
        assert_eq!(manifest.trust, ReleaseTrust::Verified);
        assert_eq!(
            manifest.service.as_ref().map(|s| s.kind),
            Some(ServiceKind::SystemdUser)
        );
        assert!(manifest.extra.contains_key("later"));
        assert_eq!(serde_json::to_value(&manifest).unwrap(), source);

        let mut bare = manifest;
        bare.helper = None;
        bare.service = None;
        bare.extra.clear();
        let written = serde_json::to_value(&bare).unwrap();
        assert!(written.get("helper").is_none() && written.get("service").is_none());
    }

    #[test]
    fn every_word_is_written_as_the_spec_names_it() {
        for method in [
            InstallMethod::Script,
            InstallMethod::Desktop,
            InstallMethod::Package,
            InstallMethod::Unmanaged,
        ] {
            assert_eq!(serde_json::to_value(method).unwrap(), method.as_str());
        }
        for trust in [
            ReleaseTrust::Verified,
            ReleaseTrust::Development,
            ReleaseTrust::Unsigned,
        ] {
            assert_eq!(serde_json::to_value(trust).unwrap(), trust.as_str());
        }
        for kind in [
            ServiceKind::SystemdUser,
            ServiceKind::LaunchdAgent,
            ServiceKind::ScheduledTask,
            ServiceKind::SystemdSystem,
            ServiceKind::LaunchdDaemon,
            ServiceKind::WindowsService,
        ] {
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.as_str());
            assert_eq!(
                kind.system(),
                kind.as_str().starts_with("systemd_system")
                    || kind.as_str().starts_with("launchd_daemon")
                    || kind.as_str().starts_with("windows_service")
            );
        }
        assert_eq!(
            serde_json::to_value(UpdateOutcome::RollbackFailed).unwrap(),
            "rollback_failed"
        );
        assert_eq!(
            serde_json::to_value(UpdateOutcome::PreflightFailed).unwrap(),
            "preflight_failed"
        );
        assert_eq!(
            serde_json::to_value(UpdatePhase::RestartNeeded).unwrap(),
            "restart_needed"
        );
    }

    #[test]
    fn a_check_record_says_when_and_why() {
        let source = json!({
            "schema_version": 1, "at": "2026-11-16T10:00:00.000Z", "pointer_sha256": "ab".repeat(32),
            "error": { "reason": "RELEASE_UNSIGNED", "message": "not signed",
                       "at": "2026-11-16T10:00:00.000Z" }
        });
        let record: CheckRecord = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(
            record.error.as_ref().map(|e| e.reason.as_str()),
            Some("RELEASE_UNSIGNED")
        );
        assert_eq!(serde_json::to_value(&record).unwrap(), source);
        let clean = json!({ "schema_version": 1, "at": "2026-11-16T10:00:00.000Z" });
        let record: CheckRecord = serde_json::from_value(clean.clone()).unwrap();
        assert_eq!(serde_json::to_value(&record).unwrap(), clean);
    }

    #[test]
    fn the_floors_are_per_channel_and_zero_when_unknown() {
        let floors: TrustFloors =
            serde_json::from_value(json!({ "schema_version": 1, "floors": { "edge": 1204 } }))
                .unwrap();
        assert_eq!(floors.floor(Channel::Edge), 1204);
        assert_eq!(floors.floor(Channel::Stable), 0);
        assert_eq!(
            serde_json::to_value(&floors).unwrap(),
            json!({ "schema_version": 1, "floors": { "edge": 1204 } })
        );
    }

    #[test]
    fn a_service_status_says_at_least_registered_and_running() {
        let none = serde_json::to_value(ServiceRegistration::default()).unwrap();
        assert_eq!(none, json!({ "registered": false, "running": false }));
        let full = ServiceRegistration {
            registered: true,
            kind: Some(ServiceKind::ScheduledTask),
            name: Some("\\Ever\\Fire".to_owned()),
            running: true,
            pid: Some(42),
            since: None,
            last_exit: Some(0),
            linger: None,
            reason: None,
        };
        let back: ServiceRegistration =
            serde_json::from_value(serde_json::to_value(&full).unwrap()).unwrap();
        assert_eq!(back, full);
    }

    #[test]
    fn an_update_status_and_a_history_line_round_trip() {
        let line = json!({
            "at": "2026-11-16T10:00:00.000Z", "from": "0.7.0-edge.1200", "to": "0.7.0-edge.1204",
            "sequence": 1204, "channel": "edge", "trust": "verified", "method": "script",
            "outcome": "rolled_back", "reason": "HEALTH_TIMEOUT"
        });
        let read: UpdateHistoryLine = serde_json::from_value(line.clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), line);

        let status = json!({
            "mode": "ask", "channel": "edge", "checks": true,
            "running": { "version": "0.7.0-edge.1200", "sequence": 1200, "trust": "verified" },
            "available": {
                "schema_version": 1, "channel": "edge", "sequence": 1204,
                "version": "0.7.0-edge.1204", "layout_version": 1, "trust": "verified",
                "checked_at": "2026-11-16T10:00:00.000Z", "applies": "ask"
            },
            "in_progress": { "phase": "probation", "sequence": 1204,
                             "deadline": "2026-11-16T10:05:00.000Z" },
            "last_outcome": line,
            "install": { "method": "script", "scope": "user", "writable": true },
            "helper": { "placed": false, "current": false },
            "offers": ["check", "apply", "channel"]
        });
        let read: UpdateStatus = serde_json::from_value(status.clone()).unwrap();
        assert_eq!(
            read.offers,
            [UpdateOffer::Check, UpdateOffer::Apply, UpdateOffer::Channel]
        );
        assert_eq!(serde_json::to_value(&read).unwrap(), status);

        let watch = json!({
            "schema_version": 1, "sequence": 1204, "channel": "edge", "from": "0.7.0-edge.1200",
            "to": "0.7.0-edge.1204", "trust": "development",
            "started": "2026-11-16T10:00:00.000Z", "deadline": "2026-11-16T10:05:00.000Z",
            "ready": [], "root_kept": false
        });
        let read: WatchState = serde_json::from_value(watch.clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), watch);
    }
}
