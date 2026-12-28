// SPDX-License-Identifier: Apache-2.0
//! Turning a stored selection into a brain (spec F07).
//!
//! One function, so every surface — the command line, the local API, the agent loop — opens a
//! brain the same way and gets the same refusals. Note what it refuses to invent: a provider's
//! address. Fire holds none in code (D-F07-4); it comes from the knowledge base's provider
//! article or from the user, and a selection without one is an error with a sentence saying so,
//! not a guess at a hostname.

use std::sync::Arc;

use crate::brain::{Brain, BrainInfo, BrainKind};
use crate::capability::CapabilityTable;
use crate::cloud::shared::{Credentials, EverCredentials, KeyCredentials, KeySource};
use crate::cloud::{AnthropicBrain, CompatibleBrain, GeminiBrain};
use crate::knowledge::KnowledgeError;
use crate::local::LocalBrain;
use crate::none::NoBrain;
use crate::selection::BrainSelection;
use crate::transport::{NoTransport, TokenProvider, Transport};

/// Where the hosted gateway is; where it runs is not decided here (spec F08, Q-F08-1). A caller may
/// name another address; nothing else in Fire depends on it.
pub const DEFAULT_GATEWAY: &str = "https://setup-brain.ever.co/v1";

/// Why a brain could not be opened.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpenError {
    /// The selection names a provider but no address, and Fire holds none.
    #[error(
        "no address is set for `{provider}`; the knowledge base's provider article carries it, \
         or pass one with --base-url"
    )]
    MissingBaseUrl {
        /// The provider that was named.
        provider: String,
    },
    /// The selection names no model.
    #[error("no model is set for `{provider}`; pass one with --model")]
    MissingModel {
        /// The provider that was named.
        provider: String,
    },
    /// The selection names a provider this build has no adapter for, and no compatible address.
    #[error("`{provider}` is not one of the shapes Fire speaks, and no compatible address was set")]
    UnknownProvider {
        /// The provider that was named.
        provider: String,
    },
    /// A local brain was chosen and no sidecar is running.
    #[error("the local brain has no running server; start one first")]
    NoSidecar,
    /// The knowledge base could not be read.
    #[error(transparent)]
    Knowledge(#[from] KnowledgeError),
}

/// Everything a brain needs besides the selection itself.
pub struct OpenContext {
    /// How a request leaves the machine. [`NoTransport`] by default, which is what this binary
    /// has (D-F07-14).
    pub transport: Arc<dyn Transport>,
    /// What may be asked of each model.
    pub capabilities: CapabilityTable,
    /// Where the user's provider key comes from, for `byok`.
    pub key: Option<Box<dyn KeySource>>,
    /// Where the Ever token comes from, for `ever`.
    pub tokens: Option<Arc<dyn TokenProvider>>,
    /// The address of a running local sidecar, for `local`.
    pub local_base_url: Option<String>,
    /// The hosted gateway's address.
    pub gateway_url: String,
}

impl Default for OpenContext {
    fn default() -> Self {
        Self {
            transport: Arc::new(NoTransport),
            capabilities: CapabilityTable::new(),
            key: None,
            tokens: None,
            local_base_url: None,
            gateway_url: DEFAULT_GATEWAY.to_owned(),
        }
    }
}

impl OpenContext {
    /// A context with nothing but the defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// The same context with this transport.
    #[must_use]
    pub fn with_transport(mut self, transport: Arc<dyn Transport>) -> Self {
        self.transport = transport;
        self
    }

    /// The same context with this capability table.
    #[must_use]
    pub fn with_capabilities(mut self, capabilities: CapabilityTable) -> Self {
        self.capabilities = capabilities;
        self
    }

    /// The same context with this key source.
    #[must_use]
    pub fn with_key(mut self, key: Box<dyn KeySource>) -> Self {
        self.key = Some(key);
        self
    }

    /// The same context with this sign-in session.
    #[must_use]
    pub fn with_tokens(mut self, tokens: Arc<dyn TokenProvider>) -> Self {
        self.tokens = Some(tokens);
        self
    }

    /// The same context with a running sidecar's address.
    #[must_use]
    pub fn with_local_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.local_base_url = Some(base_url.into());
        self
    }

    /// The same context with another gateway address.
    #[must_use]
    pub fn with_gateway_url(mut self, url: impl Into<String>) -> Self {
        self.gateway_url = url.into();
        self
    }
}

/// Opens the brain a selection names.
pub fn open(selection: &BrainSelection, context: OpenContext) -> Result<Box<dyn Brain>, OpenError> {
    match selection.kind {
        BrainKind::None => Ok(Box::new(NoBrain::new())),
        BrainKind::Local => {
            let base_url = selection
                .base_url
                .clone()
                .or_else(|| context.local_base_url.clone())
                .ok_or(OpenError::NoSidecar)?;
            Ok(Box::new(LocalBrain::new(
                selection.brain_id.clone().unwrap_or_default(),
                selection.model.clone().unwrap_or_default(),
                base_url,
                context.transport,
            )))
        }
        BrainKind::Ever => {
            // With no session, the brain reports that nobody is signed in — which is the thing
            // to do about it — rather than sending an empty header to be refused far away.
            let tokens = context
                .tokens
                .unwrap_or_else(|| Arc::new(crate::transport::NotSignedIn));
            let credentials: Box<dyn Credentials> = Box::new(EverCredentials::new(tokens));
            Ok(Box::new(CompatibleBrain::ever(
                selection.model.clone(),
                selection
                    .base_url
                    .clone()
                    .unwrap_or_else(|| context.gateway_url.clone()),
                context.transport,
                credentials,
            )))
        }
        BrainKind::Byok => open_byok(selection, context),
    }
}

/// The user's own key, on one of the three shapes or on a compatible address.
fn open_byok(
    selection: &BrainSelection,
    context: OpenContext,
) -> Result<Box<dyn Brain>, OpenError> {
    let provider = selection.provider.clone().unwrap_or_default();
    let short = provider.rsplit('.').next().unwrap_or(&provider).to_owned();
    let model = selection
        .model
        .clone()
        .ok_or_else(|| OpenError::MissingModel {
            provider: provider.clone(),
        })?;
    let base_url = selection
        .base_url
        .clone()
        .ok_or_else(|| OpenError::MissingBaseUrl {
            provider: provider.clone(),
        })?;

    let capability = context.capabilities.get(&short, &model);
    let info =
        BrainInfo::cloud(BrainKind::Byok, provider.clone(), model).with_capability(capability);
    let key = context.key.unwrap_or_else(|| {
        // No key source is not an empty key: the adapter asks for one per request and reports
        // `Auth` when there is none.
        Box::new(MissingKey)
    });

    Ok(match short.as_str() {
        "anthropic" => Box::new(AnthropicBrain::new(
            info,
            base_url,
            context.transport,
            Box::new(KeyCredentials::header("x-api-key", key)),
        )),
        "google" | "gemini" => Box::new(GeminiBrain::new(
            info,
            base_url,
            context.transport,
            Box::new(KeyCredentials::header(
                crate::cloud::gemini::KEY_HEADER,
                key,
            )),
        )),
        // Everything else is asked in the common shape, which is what "any compatible address"
        // means. A provider that does not speak it will answer with a status, not with nonsense.
        _ => Box::new(CompatibleBrain::new(
            info,
            base_url,
            context.transport,
            Box::new(KeyCredentials::bearer(key)),
        )),
    })
}

/// A key source with no key: it reports `Auth` rather than sending an empty header.
struct MissingKey;

impl KeySource for MissingKey {
    fn key(&self) -> Result<fire_state::SecretValue, crate::error::BrainError> {
        Err(crate::error::BrainError::Auth {
            reason: "no key is set for this provider".to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_on;
    use crate::brain::BrainCall;
    use crate::context::PromptRef;
    use crate::schema::{ActionSchema, Enumerations};
    use fire_types::RunState;

    fn call() -> BrainCall {
        BrainCall::new(
            RunState::Plan,
            PromptRef::new("prompt.plan"),
            ActionSchema::build(
                RunState::Plan,
                Enumerations::new().with_slot("text", ["cand.one"]),
            ),
        )
    }

    #[test]
    fn none_opens_with_nothing_at_all() {
        let brain = open(&BrainSelection::none(), OpenContext::new()).unwrap();
        assert_eq!(brain.info().kind, BrainKind::None);
        let output = block_on(brain.decide(call())).unwrap();
        assert_eq!(output.action.name().as_str(), "propose_slot");
    }

    #[test]
    fn a_provider_without_an_address_is_refused_rather_than_guessed() {
        let selection = BrainSelection::of(BrainKind::Byok)
            .with_provider("provider.openai")
            .with_model("model-a");
        let Err(error) = open(&selection, OpenContext::new()) else {
            panic!("an address must never be guessed");
        };
        assert!(matches!(error, OpenError::MissingBaseUrl { .. }));
        assert!(error.to_string().contains("--base-url"));
    }

    #[test]
    fn a_provider_without_a_model_is_refused() {
        let selection = BrainSelection::of(BrainKind::Byok)
            .with_provider("provider.openai")
            .with_base_url("https://example.invalid/v1");
        let Err(error) = open(&selection, OpenContext::new()) else {
            panic!("a model must never be guessed");
        };
        assert!(matches!(error, OpenError::MissingModel { .. }));
    }

    #[test]
    fn each_provider_gets_its_own_shape() {
        let selection = |provider: &str| {
            BrainSelection::of(BrainKind::Byok)
                .with_provider(provider)
                .with_model("a-model")
                .with_base_url("https://example.invalid")
        };
        for (provider, expected) in [
            ("provider.anthropic", "https://example.invalid/v1/messages"),
            (
                "provider.google",
                "https://example.invalid/models/a-model:generateContent",
            ),
            (
                "provider.openai",
                "https://example.invalid/chat/completions",
            ),
            ("something-else", "https://example.invalid/chat/completions"),
        ] {
            let transport = Arc::new(crate::transport::RecordedTransport::new());
            let brain = open(
                &selection(provider),
                OpenContext::new()
                    .with_transport(Arc::clone(&transport) as Arc<dyn Transport>)
                    .with_key(Box::new(crate::cloud::FixedKey::new(
                        fire_state::SecretValue::new("k"),
                    ))),
            )
            .unwrap();
            let _ = block_on(brain.decide(call()));
            assert_eq!(
                transport.requests().first().unwrap().url,
                expected,
                "{provider}"
            );
        }
    }

    #[test]
    fn a_byok_brain_without_a_key_reports_auth_and_sends_nothing() {
        let transport = Arc::new(crate::transport::RecordedTransport::new());
        let selection = BrainSelection::of(BrainKind::Byok)
            .with_provider("provider.openai")
            .with_model("a-model")
            .with_base_url("https://example.invalid/v1");
        let brain = open(
            &selection,
            OpenContext::new().with_transport(Arc::clone(&transport) as Arc<dyn Transport>),
        )
        .unwrap();
        let error = block_on(brain.decide(call())).unwrap_err();
        assert_eq!(error.code(), "brain_auth");
        assert!(transport.requests().is_empty(), "nothing was sent");
    }

    #[test]
    fn the_ever_brain_goes_to_the_gateway_and_needs_a_token() {
        let transport = Arc::new(crate::transport::RecordedTransport::new());
        let brain = open(
            &BrainSelection::of(BrainKind::Ever),
            OpenContext::new()
                .with_transport(Arc::clone(&transport) as Arc<dyn Transport>)
                .with_gateway_url("https://gateway.invalid/v1")
                .with_tokens(Arc::new(crate::transport::NotSignedIn)),
        )
        .unwrap();
        assert_eq!(brain.info().kind, BrainKind::Ever);
        let error = block_on(brain.decide(call())).unwrap_err();
        assert_eq!(error.code(), "brain_auth", "not signed in");
        assert_eq!(transport.requests().len(), 0, "nothing was sent");
    }

    #[test]
    fn a_local_brain_without_a_running_server_is_refused() {
        let Err(error) = open(&BrainSelection::of(BrainKind::Local), OpenContext::new()) else {
            panic!("there is no server to talk to");
        };
        assert!(matches!(error, OpenError::NoSidecar));
        let opened = open(
            &BrainSelection::of(BrainKind::Local).with_brain_id("brain.on-machine"),
            OpenContext::new().with_local_base_url("http://127.0.0.1:41234/v1"),
        )
        .unwrap();
        assert_eq!(opened.info().kind, BrainKind::Local);
        assert!(!opened.info().data_leaves_machine);
    }

    #[test]
    fn this_build_has_no_transport_so_a_cloud_brain_says_so() {
        let selection = BrainSelection::of(BrainKind::Byok)
            .with_provider("provider.openai")
            .with_model("a-model")
            .with_base_url("https://example.invalid/v1");
        let brain = open(
            &selection,
            OpenContext::new().with_key(Box::new(crate::cloud::FixedKey::new(
                fire_state::SecretValue::new("k"),
            ))),
        )
        .unwrap();
        let error = block_on(brain.decide(call())).unwrap_err();
        assert_eq!(error.code(), "brain_unavailable");
        assert!(error.to_string().contains("no network transport"));
    }
}
