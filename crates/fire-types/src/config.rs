// SPDX-License-Identifier: Apache-2.0
//! Settings (`config.json`).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::telemetry::DecidedBy;
use crate::{InstallScope, Intent, Timestamp};

/// The default listen address: loopback, port 3473.
pub const DEFAULT_LISTEN: &str = "127.0.0.1:3473";

/// `config.json`: the settings of this install. Every field has a default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Config {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// Address and port the local server listens on.
    #[serde(default = "default_listen")]
    pub listen: String,
    /// Where model files are stored, when not under the state root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_dir: Option<String>,
    /// The chosen intent, once the user chose one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<Intent>,
    /// What may be shared.
    #[serde(default)]
    pub sharing: Sharing,
    /// How long local telemetry is kept, and how often it is taken (spec F18, D-F18-4).
    /// Written only when a setting differs from its default.
    #[serde(default, skip_serializing_if = "TelemetrySettings::is_default")]
    pub telemetry: TelemetrySettings,
    /// How Fire itself is updated.
    #[serde(default)]
    pub updates: Updates,
    /// Who may call the model endpoint without a key, and which web pages may call it (spec F11,
    /// `AR-F11-F14-1`, `AR-F11-F14-2`; spec F01, D-F01-52). Written only when a setting differs
    /// from its default.
    #[serde(default, skip_serializing_if = "EndpointSettings::is_default")]
    pub endpoint: EndpointSettings,
    /// How risky steps and reboots are handled.
    #[serde(default)]
    pub policy: Policy,
    /// Fields written by a newer Fire; kept when the file is rewritten.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

fn default_listen() -> String {
    DEFAULT_LISTEN.to_owned()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: crate::SCHEMA_VERSION,
            listen: default_listen(),
            models_dir: None,
            intent: None,
            sharing: Sharing::default(),
            telemetry: TelemetrySettings::default(),
            updates: Updates::default(),
            endpoint: EndpointSettings::default(),
            policy: Policy::default(),
            extra: BTreeMap::new(),
        }
    }
}

impl Config {
    /// The defaults for a new install: a user-scope install asks before a risky step, a
    /// system-scope install runs them by itself.
    pub fn for_scope(scope: InstallScope) -> Self {
        let risky_steps = match scope {
            InstallScope::User => RiskySteps::Ask,
            InstallScope::System => RiskySteps::Auto,
        };
        Self {
            policy: Policy {
                risky_steps,
                reboot: RebootPolicy::Ask,
            },
            ..Self::default()
        }
    }
}

/// What may leave the machine (spec F18, D-F18-10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Sharing {
    /// Share anonymous hardware and benchmark results. On by default, switchable in setup.
    /// Nothing is sent while `shown_at` is absent, whatever this says.
    #[serde(default = "enabled")]
    pub results: bool,
    /// When the switch was shown to a person, or decided by a flag or a controller. Absent:
    /// never — and then nothing leaves the machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_at: Option<Timestamp>,
    /// When the switch was last turned on. Absent: it was left at its default, and `shown_at`
    /// counts in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_since: Option<Timestamp>,
    /// Who decided it last. Absent: nobody yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<DecidedBy>,
    /// An ingest for tests and demos (D-F18-15). Read only by a build that is not a release
    /// build; a release build sends only to the address compiled in for its channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
}

const fn enabled() -> bool {
    true
}

impl Default for Sharing {
    fn default() -> Self {
        Self {
            results: true,
            shown_at: None,
            on_since: None,
            decided_by: None,
            endpoint: None,
        }
    }
}

/// The model endpoint's two settings a person changes on the dashboard's Connect page (spec F14,
/// D-F14-17). Both are off by default.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct EndpointSettings {
    /// A program on this machine may call the endpoint without a key: a request that carries
    /// neither an `Origin` nor a `Sec-Fetch-Site` header — which a browser always sends one of —
    /// is let through without one. Off: every request needs a key (`AR-F11-F14-1`).
    #[serde(default)]
    pub keyless_loopback: bool,
    /// Web pages allowed to call the endpoint from a browser, each an exact `scheme://host[:port]`,
    /// never a wildcard and never `null`. A page so allowed still needs a key (`AR-F11-F14-2`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cors_origins: Vec<String>,
}

impl EndpointSettings {
    /// Whether both settings are at their defaults, so the file is written without them.
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

/// Local telemetry's own operating parameters (spec F18, D-F18-2, D-F18-4): Fire's, not
/// knowledge about machines. A window of 0 keeps nothing of that kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TelemetrySettings {
    /// How often the server samples, in seconds. At least 1.
    #[serde(default = "sample_seconds")]
    pub sample_seconds: u32,
    /// How long samples are kept, in hours.
    #[serde(default = "samples_hours")]
    pub samples_hours: u32,
    /// How long minutes are kept, in days.
    #[serde(default = "thirty_days")]
    pub minutes_days: u32,
    /// How long events are kept, in days.
    #[serde(default = "thirty_days")]
    pub events_days: u32,
}

const fn sample_seconds() -> u32 {
    10
}

const fn samples_hours() -> u32 {
    24
}

const fn thirty_days() -> u32 {
    30
}

impl Default for TelemetrySettings {
    fn default() -> Self {
        Self {
            sample_seconds: sample_seconds(),
            samples_hours: samples_hours(),
            minutes_days: thirty_days(),
            events_days: thirty_days(),
        }
    }
}

impl TelemetrySettings {
    /// Whether every setting is its default, so that the section need not be written.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// How Fire itself is updated (spec F17, D-F17-36 and D-F17-38).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Updates {
    /// Who applies a new release.
    #[serde(default)]
    pub mode: UpdateMode,
    /// Whether the running server checks for a new release by itself, once a day. A check
    /// carries no identifier of the machine or the person (D-F17-36).
    #[serde(default = "enabled")]
    pub check: bool,
    /// How long a new release has, after the swap, to serve again what was ready before
    /// (D-F17-41). A setting, because a large model can take minutes to load.
    #[serde(default = "default_health_timeout")]
    pub health_timeout_seconds: u32,
}

/// The default of `updates.health_timeout_seconds`.
pub const DEFAULT_HEALTH_TIMEOUT_SECONDS: u32 = 300;

const fn default_health_timeout() -> u32 {
    DEFAULT_HEALTH_TIMEOUT_SECONDS
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            mode: UpdateMode::default(),
            check: true,
            health_timeout_seconds: DEFAULT_HEALTH_TIMEOUT_SECONDS,
        }
    }
}

/// Who applies a new release of Fire.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UpdateMode {
    /// Every update asks first.
    #[default]
    Ask,
    /// Patch releases install by themselves; others ask.
    AutoPatch,
    /// Only a controller applies a release.
    Managed,
}

/// How risky steps and reboots are handled.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Policy {
    /// Steps of class S3 and S4.
    #[serde(default)]
    pub risky_steps: RiskySteps,
    /// Reboots.
    #[serde(default)]
    pub reboot: RebootPolicy,
}

/// What happens when a step needs elevation or disrupts the machine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RiskySteps {
    /// One click per step group, at the moment it runs.
    #[default]
    Ask,
    /// Runs without a click. Still reviewed recipes only.
    Auto,
}

/// What happens when a reboot is needed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RebootPolicy {
    /// Ask the user: now or later.
    #[default]
    Ask,
    /// Fire reboots the machine itself.
    #[serde(rename = "self")]
    Immediate,
    /// Report that a reboot is needed and let a controller do it.
    Delegate,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_empty_document_gets_every_default() {
        let config: Config = serde_json::from_value(json!({})).unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(config.listen, "127.0.0.1:3473");
        assert!(config.sharing.results);
        assert_eq!(
            config.sharing.shown_at, None,
            "never shown until a person sees it"
        );
        assert_eq!(config.telemetry.sample_seconds, 10);
        assert_eq!(config.telemetry.minutes_days, 30);
        assert_eq!(config.updates.mode, UpdateMode::Ask);
        assert!(config.updates.check);
        assert_eq!(config.updates.health_timeout_seconds, 300);
        assert_eq!(config.policy.risky_steps, RiskySteps::Ask);
    }

    #[test]
    fn an_updates_section_of_m6_reads_with_the_new_defaults() {
        let config: Config =
            serde_json::from_value(json!({ "updates": { "mode": "auto_patch" } })).unwrap();
        assert_eq!(config.updates.mode, UpdateMode::AutoPatch);
        assert!(config.updates.check);
        assert_eq!(config.updates.health_timeout_seconds, 300);
        let off: Config = serde_json::from_value(
            json!({ "updates": { "check": false, "health_timeout_seconds": 900 } }),
        )
        .unwrap();
        assert!(!off.updates.check);
        assert_eq!(off.updates.health_timeout_seconds, 900);
    }

    #[test]
    fn scope_decides_the_risky_step_default() {
        assert_eq!(
            Config::for_scope(InstallScope::User).policy.risky_steps,
            RiskySteps::Ask
        );
        assert_eq!(
            Config::for_scope(InstallScope::System).policy.risky_steps,
            RiskySteps::Auto
        );
    }

    #[test]
    fn keeps_fields_it_does_not_know_and_writes_reboot_self() {
        let source = json!({
            "schema_version": 1,
            "listen": "127.0.0.1:4000",
            "intent": "faster",
            "sharing": { "results": false },
            "updates": { "mode": "managed", "check": true, "health_timeout_seconds": 300 },
            "policy": { "risky_steps": "auto", "reboot": "self" },
            "bandwidth_cap_kbps": 5000
        });
        let config: Config = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(config.policy.reboot, RebootPolicy::Immediate);
        assert_eq!(config.intent, Some(Intent::Faster));
        assert_eq!(serde_json::to_value(&config).unwrap(), source);
    }
}
