// SPDX-License-Identifier: Apache-2.0
//! What may be asked of each thing a document describes, now (spec F12, `AR-F12-F14-12`; spec
//! F14, D-F14-8; spec F01, D-F01-52).
//!
//! A document a person acts on lists the acts this server would accept for each thing in it, in
//! the fixed order of `Act`: an engine instance's `start`, `stop`, `restart`; a model's `load`,
//! `unload`; a key's `revoke`. The page draws a button for exactly these. Nothing is offered by a
//! server without a `Host`, by one that serves no model endpoint (for the instances), or while
//! the `Host` carries a run, whose engines are its own (D-F12-68).

use fire_types::endpoint::ResidencyView;
use fire_types::service::{ServiceState, ServiceStatus};
use fire_types::{Act, KeyShown};

use crate::view::ReadView;

/// Whether this server takes acts on its engines now.
fn engines_take_acts(view: &ReadView) -> bool {
    view.endpoint().is_some()
        && view
            .host()
            .is_some_and(|host| host.writes() && host.carried().is_none())
}

/// The acts an engine instance in `state` takes: a running one is stopped or restarted, one that
/// is not running is started; one on its way up or down takes none until it is there.
pub(crate) fn of_instance(state: ServiceState) -> Vec<Act> {
    match state {
        ServiceState::Ready | ServiceState::Starting | ServiceState::Degraded => {
            vec![Act::Stop, Act::Restart]
        }
        ServiceState::Registered | ServiceState::Stopped | ServiceState::Exited => vec![Act::Start],
        ServiceState::Stopping => Vec::new(),
    }
}

/// The acts a model's instance in `state` takes through the residency: a loaded one is unloaded,
/// one that is not loaded is loaded.
pub(crate) fn of_model(state: ServiceState) -> Vec<Act> {
    match state {
        ServiceState::Ready | ServiceState::Degraded => vec![Act::Unload],
        ServiceState::Registered | ServiceState::Stopped | ServiceState::Exited => vec![Act::Load],
        ServiceState::Starting | ServiceState::Stopping => Vec::new(),
    }
}

/// The services as the server describes them, each with what it takes now.
pub(crate) fn services(view: &ReadView) -> Vec<ServiceStatus> {
    let acts = engines_take_acts(view);
    view.services()
        .into_iter()
        .map(|mut status| {
            status.offers = if acts {
                of_instance(status.state)
            } else {
                Vec::new()
            };
            status
        })
        .collect()
}

/// The residency view, each instance with what it takes now.
pub(crate) fn residency(view: &ReadView, mut residency: ResidencyView) -> ResidencyView {
    let acts = engines_take_acts(view);
    for instance in &mut residency.instances {
        instance.offers = if acts {
            of_model(instance.state)
        } else {
            Vec::new()
        };
    }
    residency
}

/// The keys, each live one revocable where the server has a `Host`.
pub(crate) fn keys(view: &ReadView, keys: Vec<KeyShown>) -> Vec<KeyShown> {
    let acts = view.host().is_some_and(crate::host::Host::writes);
    keys.into_iter()
        .map(|mut key| {
            key.offers = if acts && key.revoked.is_none() {
                vec![Act::Revoke]
            } else {
                Vec::new()
            };
            key
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_instance_is_stopped_or_restarted_and_a_stopped_one_started() {
        assert_eq!(of_instance(ServiceState::Ready), [Act::Stop, Act::Restart]);
        assert_eq!(
            of_instance(ServiceState::Degraded),
            [Act::Stop, Act::Restart]
        );
        assert_eq!(of_instance(ServiceState::Exited), [Act::Start]);
        assert_eq!(of_instance(ServiceState::Stopping), []);
        assert_eq!(of_model(ServiceState::Ready), [Act::Unload]);
        assert_eq!(of_model(ServiceState::Registered), [Act::Load]);
        assert_eq!(of_model(ServiceState::Starting), []);
    }
}
