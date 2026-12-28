// SPDX-License-Identifier: Apache-2.0
//! `Status.alerts`: what is wrong now, as the specs that know the condition say it (spec F12,
//! `AR-F12-F14-2`; spec F14, D-F14-10).
//!
//! An alert is raised by the condition its owner names, never by a threshold of this server's: the
//! hardware changed since the configuration was planned (D-F12-66's `setup.rerun`), a model that is
//! set up is not served for a reason other than being loaded on demand (F11), an engine instance is
//! degraded (F10), the knowledge base in use has expired (F03). Each carries the moment the server
//! first saw it, kept in memory: it is raised again, with a new moment, after it has cleared.
//! The alerts of later work — a newer Fire (F17), a newer engine build (F09), a release that
//! expires soon (the knowledge base's own notice period) — join the vocabulary when they are raised.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use fire_kb::KbPosture;
use fire_types::Timestamp;
use fire_types::service::{ServiceState, ServiceStatus};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::documents::services::ServedModel;
use crate::host::SetupState;

/// What an alert is about. The list is closed, and only ever added to.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum AlertCode {
    /// The machine's hardware is not the one the configuration in use was planned for: plan again.
    #[serde(rename = "PROFILE_CHANGED")]
    ProfileChanged,
    /// An engine instance that serves a model is degraded.
    #[serde(rename = "MODEL_DEGRADED")]
    ModelDegraded,
    /// A model that is set up is not served, for a reason other than being loaded on demand.
    #[serde(rename = "MODEL_NOT_SERVED")]
    ModelNotServed,
    /// The knowledge base in use has expired, and no newer release could be verified.
    #[serde(rename = "KB_EXPIRED")]
    KbExpired,
}

/// What an alert is about, by an id another document states.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AlertSubject {
    /// What kind of thing: `service` (its `service_id`), `kb` (the release).
    pub kind: String,
    /// Its id, as the document that describes it states it.
    pub id: String,
}

/// One alert.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Alert {
    /// What is wrong.
    pub code: AlertCode,
    /// One sentence for a person, in the server's words.
    pub sentence: String,
    /// When this server first saw it.
    pub since: Timestamp,
    /// What it is about, where it is about one thing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<AlertSubject>,
}

/// The moment each alert was first seen, by its code and subject. In memory only.
#[derive(Debug, Default)]
pub(crate) struct Raised(Mutex<BTreeMap<(AlertCode, String), Timestamp>>);

impl Raised {
    /// The alerts that hold now, each with the moment it was first seen; those that cleared are
    /// forgotten, so a later one is a new alert.
    fn stamp(&self, now: Vec<(AlertCode, String, Option<AlertSubject>)>) -> Vec<Alert> {
        let mut raised = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let keys: Vec<(AlertCode, String)> = now
            .iter()
            .map(|(code, _, subject)| {
                (
                    *code,
                    subject.as_ref().map_or_else(String::new, |s| s.id.clone()),
                )
            })
            .collect();
        raised.retain(|key, _| keys.contains(key));
        now.into_iter()
            .zip(keys)
            .map(|((code, sentence, subject), key)| {
                let since = *raised.entry(key).or_insert_with(Timestamp::now);
                Alert {
                    code,
                    sentence,
                    since,
                    subject,
                }
            })
            .collect()
    }
}

/// The word a slot loaded on demand is said with while it is not loaded (D-F12-43): no fault.
const ON_DEMAND: &str = "ON_DEMAND";

fn service(id: &str) -> AlertSubject {
    AlertSubject {
        kind: "service".to_owned(),
        id: id.to_owned(),
    }
}

/// The alerts that hold for what the status is made of, in the order of D-F14-10's table: the
/// setup's, then each model's in the order of `active.json`, then each instance's, then the
/// knowledge base's.
pub(crate) fn alerts(
    raised: &Raised,
    setup: Option<&SetupState>,
    models: &[ServedModel],
    services: &[ServiceStatus],
    kb: Option<KbPosture>,
) -> Vec<Alert> {
    let mut now = Vec::new();
    if setup.is_some_and(|setup| setup.rerun.is_some()) {
        now.push((
            AlertCode::ProfileChanged,
            "This machine's hardware is not the one its models were planned for. Plan again to fit what it has now."
                .to_owned(),
            None,
        ));
    }
    for model in models {
        if model.serving || model.reason.as_deref() == Some(ON_DEMAND) {
            continue;
        }
        let why = model.reason.as_deref().unwrap_or("not stated");
        now.push((
            AlertCode::ModelNotServed,
            format!(
                "The model {} of the slot {} is not served ({why}).",
                model.model, model.slot
            ),
            Some(service(&model.service_id.to_string())),
        ));
    }
    for instance in services {
        if instance.state == ServiceState::Degraded {
            now.push((
                AlertCode::ModelDegraded,
                format!(
                    "The engine instance that serves {} is degraded.",
                    instance.model
                ),
                Some(service(&instance.service_id.to_string())),
            ));
        }
    }
    if kb == Some(KbPosture::Expired) {
        now.push((
            AlertCode::KbExpired,
            "The knowledge base in use has expired, and no newer release could be verified. Sync it."
                .to_owned(),
            None,
        ));
    }
    raised.stamp(now)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn an_alert_keeps_its_moment_while_it_holds_and_gets_a_new_one_after_it_cleared() {
        let raised = Raised::default();
        let once = || alerts(&raised, None, &[], &[], Some(KbPosture::Expired));
        let first = once();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].code, AlertCode::KbExpired);
        assert_eq!(once()[0].since, first[0].since);
        assert_eq!(
            alerts(&raised, None, &[], &[], Some(KbPosture::Fresh)),
            Vec::new()
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert_ne!(once()[0].since, first[0].since);
    }

    #[test]
    fn a_model_loaded_on_demand_is_no_alert_and_one_not_served_is() {
        let model = |serving: bool, reason: Option<&str>| ServedModel {
            model: "model.example".to_owned(),
            slot: "text".to_owned(),
            service_id: "svc_01JD3W5N8Q0000000000000009".parse().unwrap(),
            resident: false,
            serving,
            reason: reason.map(str::to_owned),
            untested: None,
        };
        let raised = Raised::default();
        let models = [
            model(false, Some(ON_DEMAND)),
            model(true, None),
            model(false, Some("EXITED")),
        ];
        let said = alerts(&raised, None, &models, &[], None);
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].code, AlertCode::ModelNotServed);
        assert_eq!(
            said[0].subject.as_ref().unwrap().id,
            "svc_01JD3W5N8Q0000000000000009"
        );
        assert!(said[0].sentence.contains("EXITED"));
        assert_eq!(
            serde_json::to_value(&said[0]).unwrap()["code"],
            "MODEL_NOT_SERVED"
        );
    }
}
