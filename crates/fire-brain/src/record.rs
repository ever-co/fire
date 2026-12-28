// SPDX-License-Identifier: Apache-2.0
//! "What is sent to the brain" (spec F07, D-F07-7).
//!
//! Every call produces one of these, the journal keeps it and the setup view shows it. It is made
//! from the same blocks the transport is handed, so the panel cannot disagree with the wire — and
//! it is passed through F01's redactor at the secrets-and-identity level before it is written,
//! so it cannot carry a key, a home folder or a host name even if a caller put one in a block.

use fire_state::{Redactor, Scrub};
use fire_types::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::brain::{BrainInfo, BrainKind};
use crate::context::{Block, ContextBlocks};

/// Which brain a call went to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrainIdentity {
    /// Which of the four kinds.
    pub kind: BrainKind,
    /// The provider, for the two kinds that have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// The model, as the knowledge base or the user names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// The exact blocks one call carried, with their token counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentRecord {
    /// When the call was made.
    pub at: Timestamp,
    /// Which brain it went to.
    pub brain: BrainIdentity,
    /// Which state it was made in.
    pub state: String,
    /// Which prompt template it used.
    pub prompt: String,
    /// The blocks, in the order they were sent.
    pub blocks: Vec<Block>,
    /// About how many tokens they were together.
    pub total_tokens: usize,
    /// Whether this kind of brain sends them off the machine.
    pub leaves_machine: bool,
    /// A short digest, so a journal entry and a panel can be matched up.
    pub digest: String,
}

impl SentRecord {
    /// Records what a call is about to send.
    pub fn of(info: &BrainInfo, state: &str, prompt: &str, context: &ContextBlocks) -> Self {
        let blocks = context.blocks().to_vec();
        Self {
            at: Timestamp::now(),
            brain: BrainIdentity {
                kind: info.kind,
                provider: info.provider.clone(),
                model: info.model.clone(),
            },
            state: state.to_owned(),
            prompt: prompt.to_owned(),
            total_tokens: context.tokens(),
            leaves_machine: info.data_leaves_machine,
            digest: digest(&context.render()),
            blocks,
        }
    }

    /// The record as it is written, with credentials and identity removed.
    ///
    /// Nothing should reach this that needs removing — the blocks are built from a profile summary
    /// that never held identity in the first place — which is exactly why it is cheap to run and
    /// worth running.
    pub fn redacted(&self, redactor: &Redactor) -> Value {
        let mut value = serde_json::to_value(self).unwrap_or(Value::Null);
        redactor.redact_json(&mut value, Scrub::SecretsAndIdentity);
        value
    }

    /// The text of the blocks, as the transport is handed it.
    pub fn rendered(&self) -> String {
        let mut context = ContextBlocks::new();
        for block in &self.blocks {
            context = context.with(block.name, block.label.clone(), &block.text);
        }
        context.render()
    }
}

/// A short, stable digest for correlating a record with a journal entry.
///
/// Not a security property and not a signature: FNV-1a over the rendered text, written as hex. It
/// answers "is the panel showing the same call as this journal line", and nothing else.
pub fn digest(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::BrainInfo;
    use crate::context::BlockName;
    use fire_state::RedactorConfig;

    fn info() -> BrainInfo {
        BrainInfo::cloud(BrainKind::Byok, "provider.one", "model-a")
    }

    fn context() -> ContextBlocks {
        ContextBlocks::new()
            .with(BlockName::Goal, "run", "choose a text model")
            .with(BlockName::Machine, "probe", "16 GB of memory, 8 cores")
    }

    #[test]
    fn a_record_holds_the_blocks_and_their_counts() {
        let record = SentRecord::of(&info(), "PLAN", "prompt.plan", &context());
        assert_eq!(record.blocks.len(), 2);
        assert_eq!(record.total_tokens, context().tokens());
        assert!(record.leaves_machine);
        assert_eq!(record.brain.model.as_deref(), Some("model-a"));
        assert_eq!(record.state, "PLAN");
    }

    #[test]
    fn the_record_is_what_the_transport_is_handed() {
        let context = context();
        let record = SentRecord::of(&info(), "PLAN", "prompt.plan", &context);
        assert_eq!(record.rendered(), context.render());
        assert_eq!(record.digest, digest(&context.render()));
    }

    #[test]
    fn the_record_carries_no_key_no_home_and_no_host() {
        let redactor = Redactor::new(RedactorConfig {
            home: Some("/home/sam".to_owned()),
            host: Some("sams-laptop".to_owned()),
            secrets: vec!["super-secret-value".to_owned()],
            ..RedactorConfig::default()
        });
        let context = ContextBlocks::new().with(
            BlockName::LastResult,
            "step",
            "wrote /home/sam/models on sams-laptop with super-secret-value",
        );
        let record = SentRecord::of(&info(), "EXECUTE", "prompt.execute", &context);
        let written = record.redacted(&redactor).to_string();
        assert!(!written.contains("/home/sam"));
        assert!(!written.contains("sams-laptop"));
        assert!(!written.contains("super-secret-value"));
    }

    #[test]
    fn the_local_brain_says_nothing_leaves_the_machine() {
        let local = BrainInfo::local("brain.local", "a-model");
        let record = SentRecord::of(&local, "PLAN", "prompt.plan", &context());
        assert!(!record.leaves_machine);
    }

    #[test]
    fn the_digest_changes_with_the_content_and_not_with_the_clock() {
        let first = digest("one");
        assert_eq!(first, digest("one"));
        assert_ne!(first, digest("two"));
        assert_eq!(first.len(), 16);
    }
}
