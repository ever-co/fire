// SPDX-License-Identifier: Apache-2.0
//! The brains that answer from somewhere else (spec F07, D-F07-13).
//!
//! Three thin hand-written adapters and the common shape they share. Each adapter owns four
//! things and nothing more: how a request is built, how an answer is read, how a status becomes
//! one of Fire's five errors, and which limit headers it understands. Everything else — the
//! validation, the streaming, the loop detection, the accounting, the one retry — is in
//! [`shared`], so three providers cannot grow three different ideas of what a refusal is.
//!
//! None of them opens a socket: they speak through [`Transport`](crate::transport::Transport),
//! which this binary does not implement yet (D-F07-14).

pub mod anthropic;
pub mod compatible;
pub mod gemini;
pub mod shared;

pub use anthropic::AnthropicBrain;
pub use compatible::{CompatibleBrain, TOOL_NAME};
pub use gemini::GeminiBrain;
pub use shared::{
    Credentials, EverCredentials, FixedKey, KeyCredentials, KeySource, NoCredentials, Shape,
    StoredKey,
};
