// SPDX-License-Identifier: Apache-2.0
//! `GET /v1/models` (spec F11, D-F11-11, D-F11-20, D-F11-24): Fire's own answer, served in
//! every state — an empty list when nothing is set up, and otherwise every configured model
//! with what a client needs to know of it.

use fire_types::endpoint::{
    ActiveConfig, ModelCard, ModelCardFire, ModelObject, ModelState, Route,
};

use crate::registry::{Backend, BackendState, Backends};
use crate::residency::{CardSays, Residency};

/// Who the list says a model belongs to: one fixed word.
const OWNER: &str = "fire";

/// Every configured model, with its state at this moment. Asking never loads anything and
/// never waits for a load (D-F11-57).
pub(crate) fn cards(
    active: Option<&ActiveConfig>,
    backends: &dyn Backends,
    residency: &Residency,
) -> Vec<ModelCard> {
    let Some(active) = active else {
        return Vec::new();
    };
    // Seconds since 1970, as clients of this shape expect.
    let created = i64::try_from(active.at.unix_millis() / 1000).unwrap_or(0);
    active
        .slots
        .iter()
        .map(|slot| {
            let found = backends.lookup(slot.service_id);
            let backend = found.as_ref().map(|backend| backend.state);
            let mut state = match backend {
                Some(BackendState::Ready) => ModelState::Ready,
                Some(BackendState::Starting | BackendState::Restarting) => ModelState::Starting,
                Some(BackendState::NotRunning | BackendState::Degraded) | None => {
                    ModelState::Unavailable
                }
            };
            // A configuration of M3 is answered byte for byte as before (D-F11-77).
            let residency = match residency.card_state(slot.service_id, backend) {
                CardSays::AsBefore => None,
                CardSays::Mode(mode) => Some(mode),
                CardSays::Starting(mode) => {
                    state = ModelState::Starting;
                    Some(mode)
                }
                CardSays::Cold(mode) => {
                    state = ModelState::Cold;
                    Some(mode)
                }
            };
            ModelCard {
                id: slot.model.clone(),
                object: ModelObject::Model,
                created,
                owned_by: OWNER.to_owned(),
                fire: ModelCardFire {
                    slot: slot.slot.clone(),
                    state,
                    // What the engine was started with: reported, not enforced by counting.
                    context: slot.context,
                    sequences: slot.sequences,
                    // A configuration of M3 is answered byte for byte as before (D-F11-77).
                    routes: if active.devices.is_empty() {
                        Vec::new()
                    } else {
                        routes_of(&slot.slot, found.as_ref())
                    },
                    residency,
                },
            }
        })
        .collect()
}

/// The routes a model of `slot` serves here: those of its slot that its engine's statement
/// lists, in the table's order (D-F11-39, D-F11-57). None, when its instance is not known.
fn routes_of(slot: &str, backend: Option<&Backend>) -> Vec<Route> {
    let Some(backend) = backend else {
        return Vec::new();
    };
    let stated = backend
        .adapter
        .as_ref()
        .map_or(&backend.api.routes, |adapter| &adapter.routes);
    Route::ALL
        .into_iter()
        .filter(|route| {
            route.slot().map(fire_types::kb::Slot::as_str) == Some(slot) && stated.contains(route)
        })
        .collect()
}

/// The list as it is written to a client.
pub(crate) fn body(cards: &[ModelCard]) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({ "object": "list", "data": cards })).unwrap_or_default()
}
