// SPDX-License-Identifier: Apache-2.0
//! The engine's adapter (spec F11, D-F11-13, D-F11-43 … D-F11-46, D-F11-83, D-F11-90): which
//! routes an engine serves, where, and what is done to a request and an answer on the way.
//!
//! The statement is the release's adapter for the engine when it has one, and otherwise the
//! `api` of the instance. When both are there and differ, the model is not served: Fire does
//! not choose between two statements of the knowledge base. A route the statement does not
//! list is not served by that model. Two shapes are carried out here: `passthrough`, the
//! engine asked at its prefix followed by Fire's own path with the client's bytes, and
//! `rewrite`, the same with the members the adapter maps moved. Under either, a media helper
//! converts a form's file and a fill builds the client's format; the other two shapes are said
//! not to be built rather than skipped.

use std::collections::BTreeSet;

use fire_types::endpoint::RefusalReason;
use fire_types::service::{AdapterJobs, AdapterKind, MediaHelper, RequestPre, ResponseFill, Route};

use crate::registry::Backend;
use crate::rewrite::{self, Path};
use crate::shape;

/// What a request is, on its way to the engine and back.
#[derive(Debug, Clone)]
pub(crate) struct Plan {
    /// The path the engine is asked at.
    pub(crate) path: String,
    /// Under `rewrite`: the members moved in the request.
    pub(crate) request_map: Vec<(Path, Path)>,
    /// Under `rewrite`: the members moved in the answer.
    pub(crate) response_map: Vec<(Path, Path)>,
    /// Under `rewrite`: the members of the request that are kept, every other removed.
    /// `None`: none is removed.
    pub(crate) accepted: Option<Vec<String>>,
    /// Whether the shape is `rewrite`.
    pub(crate) rewrite: bool,
    /// The media helpers, each with the form part it converts.
    pub(crate) helpers: Vec<(MediaHelper, String)>,
    /// The fills the adapter offers.
    pub(crate) fills: Vec<ResponseFill>,
}

/// The form part a helper converts on `route` when the adapter does not say: the public
/// shape's own (D-F11-46).
fn default_part(route: Route, helper: MediaHelper) -> &'static str {
    match (route, helper) {
        (Route::ImagesEdits, MediaHelper::ImageToPng) => shape::IMAGE,
        _ => shape::FILE,
    }
}

/// What `backend` is asked at for `route`, whose path on this endpoint is `own_path`, and what
/// is done on the way.
pub(crate) fn plan(backend: &Backend, route: Route, own_path: &str) -> Result<Plan, RefusalReason> {
    let (kind, routes, prefix) = match &backend.adapter {
        Some(adapter) => {
            let stated: BTreeSet<Route> = adapter.routes.iter().copied().collect();
            let served: BTreeSet<Route> = backend.api.routes.iter().copied().collect();
            if adapter.kind != backend.api.adapter || stated != served {
                return Err(RefusalReason::AdapterConflict);
            }
            (adapter.kind, stated, adapter.path_prefix.as_deref())
        }
        None => (
            backend.api.adapter,
            backend.api.routes.iter().copied().collect(),
            None,
        ),
    };
    // A route the engine does not list is this model's answer, whatever its shape (D-F11-39).
    if !routes.contains(&route) {
        return Err(RefusalReason::ModelDoesNotServeRoute);
    }
    let rewrite = match kind {
        AdapterKind::Passthrough => false,
        AdapterKind::Rewrite => true,
        // Jobs and realtime sessions are F11 §11's phase 4.
        AdapterKind::SubmitPollFetch | AdapterKind::WsProxy => {
            return Err(RefusalReason::AdapterNotBuilt);
        }
    };
    let mut plan = Plan {
        path: String::new(),
        request_map: Vec::new(),
        response_map: Vec::new(),
        accepted: None,
        rewrite,
        helpers: Vec::new(),
        fills: Vec::new(),
    };
    if let Some(adapter) = &backend.adapter {
        let strips = adapter
            .request_pre
            .contains(&RequestPre::StripUnknownFields);
        if rewrite {
            plan.request_map = rewrite::read_map(adapter.request_map.as_ref())
                .ok_or(RefusalReason::AdapterInvalid)?;
            plan.response_map = rewrite::read_map(adapter.response_map.as_ref())
                .ok_or(RefusalReason::AdapterInvalid)?;
            if strips {
                // Removing members by a guess would change a request in silence (D-F11-44).
                let accepted = adapter
                    .accepted_fields
                    .as_ref()
                    .and_then(|fields| fields.get(&route))
                    .ok_or(RefusalReason::AdapterInvalid)?;
                plan.accepted = Some(accepted.clone());
            }
        } else if strips || adapter.request_map.is_some() || adapter.response_map.is_some() {
            // Removing or moving members is `rewrite`'s alone (D-F11-43).
            return Err(RefusalReason::AdapterInvalid);
        }
        for pre in &adapter.request_pre {
            let helper = match pre {
                RequestPre::AudioToWav16k => MediaHelper::AudioToWav16k,
                RequestPre::ImageToPng => MediaHelper::ImageToPng,
                RequestPre::StripUnknownFields => continue,
            };
            let part = adapter
                .media_parts
                .as_ref()
                .and_then(|parts| parts.get(&route))
                .and_then(|parts| parts.get(&helper))
                .map_or_else(|| default_part(route, helper).to_owned(), Clone::clone);
            plan.helpers.push((helper, part));
        }
        plan.fills.clone_from(&adapter.response_fill);
    }
    let prefix = prefix.unwrap_or_default().trim_end_matches('/');
    // A prefix is a path or nothing. One that is neither is a shape this build cannot ask.
    if !prefix.is_empty()
        && (!prefix.starts_with('/') || prefix.chars().any(|c| c.is_whitespace() || c.is_control()))
    {
        return Err(RefusalReason::AdapterNotBuilt);
    }
    plan.path = format!("{prefix}{own_path}");
    Ok(plan)
}

/// What a job's engine is asked with (D-F11-47, D-F11-100): its adapter's `jobs`, and the map
/// its body is rewritten by where it states one. A video's engine works as a job, always.
pub(crate) fn job_plan(
    backend: &Backend,
    route: Route,
) -> Result<(AdapterJobs, Vec<(Path, Path)>), RefusalReason> {
    // A job is described by the release's adapter alone: an instance's `api` states no paths.
    let adapter = backend
        .adapter
        .as_ref()
        .ok_or(RefusalReason::AdapterInvalid)?;
    let stated: BTreeSet<Route> = adapter.routes.iter().copied().collect();
    let served: BTreeSet<Route> = backend.api.routes.iter().copied().collect();
    if adapter.kind != backend.api.adapter || stated != served {
        return Err(RefusalReason::AdapterConflict);
    }
    if !stated.contains(&route) {
        return Err(RefusalReason::ModelDoesNotServeRoute);
    }
    if adapter.kind != AdapterKind::SubmitPollFetch {
        return Err(RefusalReason::AdapterInvalid);
    }
    // A workflow document is a file of the release this router is not handed (D-F11-101).
    if adapter.workflow.is_some() {
        return Err(RefusalReason::AdapterNotBuilt);
    }
    let jobs = adapter.jobs.clone().ok_or(RefusalReason::AdapterInvalid)?;
    if !crate::jobs::valid_paths(&jobs) {
        return Err(RefusalReason::AdapterInvalid);
    }
    let map =
        rewrite::read_map(adapter.request_map.as_ref()).ok_or(RefusalReason::AdapterInvalid)?;
    Ok((jobs, map))
}

/// Where a realtime session's engine is opened (D-F11-48, D-F11-109): the adapter's prefix and
/// Fire's own path, and how many sessions the instance holds (`None`: not stated, and nothing
/// but the server's bound on connections holds them).
pub(crate) fn ws_plan(
    backend: &Backend,
    own_path: &str,
) -> Result<(String, Option<u32>), RefusalReason> {
    let (kind, routes, prefix, most) = match &backend.adapter {
        Some(adapter) => {
            let stated: BTreeSet<Route> = adapter.routes.iter().copied().collect();
            let served: BTreeSet<Route> = backend.api.routes.iter().copied().collect();
            if adapter.kind != backend.api.adapter || stated != served {
                return Err(RefusalReason::AdapterConflict);
            }
            (
                adapter.kind,
                stated,
                adapter.path_prefix.as_deref(),
                adapter.max_sessions,
            )
        }
        None => (
            backend.api.adapter,
            backend.api.routes.iter().copied().collect(),
            None,
            None,
        ),
    };
    if !routes.contains(&Route::Realtime) {
        return Err(RefusalReason::ModelDoesNotServeRoute);
    }
    // A realtime session is a relayed socket, always.
    if kind != AdapterKind::WsProxy {
        return Err(RefusalReason::AdapterInvalid);
    }
    let prefix = prefix.unwrap_or_default().trim_end_matches('/');
    if !prefix.is_empty()
        && (!prefix.starts_with('/') || prefix.chars().any(|c| c.is_whitespace() || c.is_control()))
    {
        return Err(RefusalReason::AdapterNotBuilt);
    }
    Ok((format!("{prefix}{own_path}"), most))
}
