// SPDX-License-Identifier: Apache-2.0
//! Which brain this machine uses (spec F07, D-F07-19).
//!
//! The choice is stored in `config.json` under `brain`, which F01's settings document carries as
//! a field it does not know and keeps when it rewrites the file (D-F01-6). It holds a reference
//! to a key, never a key: a secret in a settings file is a secret in a backup.
//!
//! A selection that cannot be read is reported and treated as `none`, so a damaged setting
//! degrades to the path that always works rather than to no path at all.

use fire_types::Config;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::brain::BrainKind;

/// The key in `config.json` that holds the selection.
pub const CONFIG_KEY: &str = "brain";

/// The name a provider key is stored under in the secret store, for one provider.
pub fn key_ref_for(provider: &str) -> String {
    let provider = provider
        .rsplit('.')
        .next()
        .unwrap_or(provider)
        .to_lowercase();
    format!("brain.key.{provider}")
}

/// Which brain was chosen, and what it needs to be opened again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct BrainSelection {
    /// Which of the four kinds.
    pub kind: BrainKind,
    /// The knowledge base's identifier for the brain, where it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain_id: Option<String>,
    /// The provider, for a brain the user brings a key for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// The model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The address, for an OpenAI-compatible endpoint the user names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// The **name** the key is stored under in the secret store. Never the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_ref: Option<String>,
}

impl Default for BrainSelection {
    fn default() -> Self {
        Self::none()
    }
}

impl BrainSelection {
    /// No model at all: the path that always works.
    pub const fn none() -> Self {
        Self {
            kind: BrainKind::None,
            brain_id: None,
            provider: None,
            model: None,
            base_url: None,
            key_ref: None,
        }
    }

    /// A brain of this kind, with nothing else filled in yet.
    pub const fn of(kind: BrainKind) -> Self {
        Self {
            kind,
            brain_id: None,
            provider: None,
            model: None,
            base_url: None,
            key_ref: None,
        }
    }

    /// The same selection naming this knowledge-base brain.
    #[must_use]
    pub fn with_brain_id(mut self, id: impl Into<String>) -> Self {
        self.brain_id = Some(id.into());
        self
    }

    /// The same selection naming this provider, with the key reference that follows from it.
    #[must_use]
    pub fn with_provider(mut self, provider: impl Into<String>) -> Self {
        let provider = provider.into();
        self.key_ref = Some(key_ref_for(&provider));
        self.provider = Some(provider);
        self
    }

    /// The same selection naming this model.
    #[must_use]
    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// The same selection naming this address.
    #[must_use]
    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = Some(base_url.into());
        self
    }

    /// Reads the selection out of the settings.
    ///
    /// `Ok(None)` means nothing was chosen yet. `Err` carries the sentence to show, and the
    /// caller continues with [`BrainSelection::none`].
    pub fn read(config: &Config) -> Result<Option<Self>, String> {
        let Some(stored) = config.extra.get(CONFIG_KEY) else {
            return Ok(None);
        };
        serde_json::from_value(stored.clone())
            .map(Some)
            .map_err(|error| format!("the stored brain selection cannot be read ({error})"))
    }

    /// The selection a person made, as the settings store it (spec F12, D-F12-96): `None` while
    /// they store none — Fire then plans with no brain, and nobody chose that — and `none` for a
    /// stored selection that cannot be read, since someone chose something (D-F07-19).
    pub fn chosen(config: &Config) -> Option<Self> {
        match Self::read(config) {
            Ok(selection) => selection,
            Err(_) => Some(Self::none()),
        }
    }

    /// Reads it, falling back to `none` and a sentence to show when it cannot be read.
    pub fn read_or_none(config: &Config) -> (Self, Option<String>) {
        match Self::read(config) {
            Ok(Some(selection)) => (selection, None),
            Ok(None) => (Self::none(), None),
            Err(message) => (Self::none(), Some(message)),
        }
    }

    /// Writes the selection into the settings, leaving everything else as it was.
    pub fn write(&self, config: &mut Config) {
        let value = serde_json::to_value(self).unwrap_or(Value::Null);
        config.extra.insert(CONFIG_KEY.to_owned(), value);
    }

    /// Removes any stored selection.
    pub fn clear(config: &mut Config) {
        config.extra.remove(CONFIG_KEY);
    }

    /// Whether this selection needs a network.
    pub const fn needs_network(&self) -> bool {
        self.kind.needs_network()
    }

    /// One line for a person.
    pub fn summary(&self) -> String {
        match self.kind {
            BrainKind::None => "no model: the knowledge base's defaults".to_owned(),
            BrainKind::Local => match &self.brain_id {
                Some(id) => format!("a local model on this machine ({id})"),
                None => "a local model on this machine".to_owned(),
            },
            BrainKind::Ever => "the Ever brain, with sign-in".to_owned(),
            BrainKind::Byok => match (&self.provider, &self.model) {
                (Some(provider), Some(model)) => format!("your own key: {provider}, {model}"),
                (Some(provider), None) => format!("your own key: {provider}"),
                _ => "your own key".to_owned(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::InstallScope;
    use serde_json::json;

    #[test]
    fn a_selection_round_trips_without_disturbing_the_settings() {
        let mut config = Config::for_scope(InstallScope::User);
        config
            .extra
            .insert("written_by_a_newer_fire".to_owned(), json!(true));
        let listen = config.listen.clone();

        let selection = BrainSelection::of(BrainKind::Byok)
            .with_provider("provider.one")
            .with_model("model-a");
        selection.write(&mut config);

        assert_eq!(config.listen, listen);
        assert_eq!(
            config.extra.get("written_by_a_newer_fire"),
            Some(&json!(true))
        );
        assert_eq!(BrainSelection::read(&config).unwrap(), Some(selection));
    }

    #[test]
    fn nothing_chosen_is_not_an_error() {
        let config = Config::default();
        assert_eq!(BrainSelection::read(&config).unwrap(), None);
        let (selection, warning) = BrainSelection::read_or_none(&config);
        assert_eq!(selection, BrainSelection::none());
        assert!(warning.is_none());
    }

    #[test]
    fn a_damaged_selection_degrades_to_none_and_says_so() {
        let mut config = Config::default();
        config.extra.insert(
            CONFIG_KEY.to_owned(),
            json!({ "kind": "a-brain-from-mars" }),
        );
        let (selection, warning) = BrainSelection::read_or_none(&config);
        assert_eq!(selection.kind, BrainKind::None);
        assert!(
            warning
                .expect("it should say so")
                .contains("cannot be read")
        );
        // Someone chose something: what was chosen reads as `none`, not as nothing chosen.
        assert_eq!(
            BrainSelection::chosen(&config),
            Some(BrainSelection::none())
        );
    }

    /// Spec F12 A-F12-50 (D-F12-96): nothing stored is no choice; a stored one is the choice.
    #[test]
    fn a_choice_is_what_the_settings_store() {
        let mut config = Config::default();
        assert_eq!(BrainSelection::chosen(&config), None);
        BrainSelection::none().write(&mut config);
        assert_eq!(
            BrainSelection::chosen(&config),
            Some(BrainSelection::none())
        );
        BrainSelection::of(BrainKind::Local).write(&mut config);
        assert_eq!(
            BrainSelection::chosen(&config).map(|chosen| chosen.kind),
            Some(BrainKind::Local)
        );
    }

    #[test]
    fn a_selection_never_holds_a_key() {
        let selection = BrainSelection::of(BrainKind::Byok).with_provider("provider.one");
        assert_eq!(selection.key_ref.as_deref(), Some("brain.key.one"));
        let written = serde_json::to_string(&selection).unwrap();
        assert!(!written.contains("sk-"));
        assert!(written.contains("key_ref"), "a name, not a value");
        // The stored name is a valid secret-store name.
        assert!(fire_state::SecretName::new("brain.key.one").is_ok());
    }

    #[test]
    fn a_selection_can_be_cleared() {
        let mut config = Config::default();
        BrainSelection::of(BrainKind::Ever).write(&mut config);
        assert!(config.extra.contains_key(CONFIG_KEY));
        BrainSelection::clear(&mut config);
        assert!(!config.extra.contains_key(CONFIG_KEY));
    }

    #[test]
    fn each_kind_reads_as_a_sentence() {
        assert!(BrainSelection::none().summary().contains("no model"));
        assert!(
            BrainSelection::of(BrainKind::Local)
                .with_brain_id("brain.on-machine")
                .summary()
                .contains("brain.on-machine")
        );
        assert!(
            BrainSelection::of(BrainKind::Ever)
                .summary()
                .contains("sign-in")
        );
        assert!(!BrainSelection::of(BrainKind::Local).needs_network());
        assert!(BrainSelection::of(BrainKind::Ever).needs_network());
    }
}
