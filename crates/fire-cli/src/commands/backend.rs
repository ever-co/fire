// SPDX-License-Identifier: Apache-2.0
//! The parts of an instance the setup endpoint and the serving endpoint hold
//! for their request threads (F11, D-F11-70, D-F11-101).

use std::sync::Arc;

use fire_kb::Release;
use fire_types::service::{AdapterDefinition, AdapterKind, MemoryClaim, ServiceApi, ServiceSpec};

#[derive(Debug, Clone)]
pub(super) struct Known {
    pub(super) api: ServiceApi,
    pub(super) adapter: Option<AdapterDefinition>,
    pub(super) claim: Option<MemoryClaim>,
    pub(super) document: Option<Arc<[u8]>>,
}

impl Known {
    pub(super) fn new(spec: &ServiceSpec, registered: u64, release: Option<&Release>) -> Self {
        // A newer job adapter might no longer declare the workflow. Do not let
        // that change turn an old instance into a direct submit of client JSON.
        let release = release.filter(|held| {
            spec.api.adapter != AdapterKind::SubmitPollFetch || held.release() == registered
        });
        let adapter: Option<AdapterDefinition> = release.and_then(|held| {
            let entry = held
                .adapters()
                .items
                .iter()
                .find(|item| item.engine == spec.engine.as_str())?;
            let object = entry.adapter.clone().into_iter().collect();
            serde_json::from_value(serde_json::Value::Object(object)).ok()
        });
        // Even when the file is absent, keep the declaration. A workflow job must
        // then be refused rather than sending the client's body to the engine.
        let document = adapter.as_ref().and_then(|definition| {
            let name = definition.workflow.as_deref()?;
            let bytes = release?.file(name)?;
            (bytes.len() as u64 <= fire_router::Limits::default().max_body_bytes)
                .then(|| Arc::from(bytes))
        });
        Self {
            api: spec.api.clone(),
            adapter,
            claim: spec.claim.clone(),
            document,
        }
    }

    pub(super) fn workflow(&self, path: &str) -> Option<Arc<[u8]>> {
        if self.adapter.as_ref()?.workflow.as_deref()? != path {
            return None;
        }
        self.document.clone()
    }
}
