// SPDX-License-Identifier: Apache-2.0
//! Ever Fire's setup brains (spec F07).
//!
//! A brain is a small language model that helps Fire choose among things Fire has already
//! validated. There are four kinds — a local sidecar, Ever's hosted gateway, the user's own
//! provider key, and no model at all — and one trait over them, [`Brain`].
//!
//! # The property this crate exists for
//!
//! *The brain selects; Fire acts.* An answer is one [`Action`] out of a closed set, and every
//! identifier in it is a member of an [`Enumerations`] set that the caller built for that one call
//! from the signed knowledge base and the machine probe. The only way to obtain an [`Action`] is
//! [`Validator::validate`], and the only way to obtain the [`ValidId`] inside one is to look a
//! string up in those enumerations. So there is no code path here that turns a model's string into
//! a command, a path, a URL, an identifier or a number Fire did not already offer — not because
//! the documentation says so, but because the types give no other way.
//!
//! Validation runs for every kind, including the one with no model and the providers that promise
//! a schema: what a provider promises is not evidence.
//!
//! # What this crate knows
//!
//! Nothing about any particular model. The brain catalogue, the per-model capability records, the
//! prompts, the minimum machine, the licences and the prices are knowledge-base data, reached
//! through [`KnowledgeSource`] (spec F07, D-F07-4).
//!
//! # What it links
//!
//! No HTTP client, no TLS and no asynchronous runtime. Network calls go through [`Transport`],
//! which is a trait; the implementation that opens a socket is one workspace-wide decision that has
//! not been taken (D-F07-14). [`decide`](Brain::decide) returns a plain boxed future, and a
//! synchronous caller drives it with [`block_on`].

#![forbid(unsafe_code)]

pub mod action;
pub mod brain;
pub mod capability;
pub mod catalogue;
pub mod cloud;
pub mod context;
pub mod error;
pub mod knowledge;
pub mod local;
pub mod none;
pub mod record;
pub mod registry;
pub mod schema;
pub mod selection;
pub mod stream;
pub mod transport;
pub mod usage;
pub mod validate;

pub use action::{
    Action, ActionName, Alternative, ConfigChoice, Opt, ParamValue, Question, Text, ValidId,
};
pub use brain::{Brain, BrainCall, BrainFuture, BrainInfo, BrainKind, BrainOutput, Speed};
pub use capability::{Capability, CapabilitySource, CapabilityTable, Price};
pub use catalogue::{BrainCatalogue, BrainEntry, Commercial, Facts, Licence, Minimum, Term};
pub use cloud::{AnthropicBrain, CompatibleBrain, GeminiBrain};
pub use context::{Block, BlockName, ContextBlocks, PromptRef, PromptTemplate};
pub use error::{BrainError, InvalidCode, RetryAdvice};
pub use knowledge::{JsonSource, KnowledgeError, KnowledgeSource, Snippet, StaticSource};
pub use local::{Artifact, ArtifactSource, LaunchTemplate, LocalBrain, Sidecar, SidecarHandle};
pub use none::NoBrain;
pub use record::{BrainIdentity, SentRecord};
pub use registry::{OpenContext, OpenError, open};
pub use schema::{ActionSchema, Enumerations, ParamDomain};
pub use selection::BrainSelection;
pub use stream::{LoopDetector, StreamCollector, StreamEvent};
pub use transport::{
    Body, HttpRequest, HttpResponse, NoTransport, NotSignedIn, RecordedTransport, TokenProvider,
    Transport, TransportError, TransportFuture,
};
pub use usage::{Ledger, Usage};
pub use validate::{Invalid, Validator};

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};

/// Runs one future to completion on the calling thread.
///
/// This crate links no asynchronous runtime (D-F07-17). A synchronous caller — the command line,
/// one-shot mode — drives a [`Brain`] with this; an asynchronous server polls the same futures on
/// its own runtime and never calls it.
pub fn block_on<F: Future>(future: F) -> F::Output {
    /// Wakes the thread that is parked inside [`block_on`].
    struct ThreadWaker(Thread);

    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    let mut future = std::pin::pin!(future);
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut context = Context::from_waker(&waker);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return value,
            Poll::Pending => thread::park(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_on_runs_a_ready_future() {
        assert_eq!(block_on(async { 1 + 1 }), 2);
    }

    #[test]
    fn block_on_runs_a_future_woken_from_another_thread() {
        use std::sync::Mutex;
        use std::task::Waker;

        #[derive(Default)]
        struct Shared {
            done: bool,
            waker: Option<Waker>,
        }
        let shared = Arc::new(Mutex::new(Shared::default()));
        let theirs = Arc::clone(&shared);
        thread::spawn(move || {
            thread::sleep(std::time::Duration::from_millis(20));
            let mut held = theirs.lock().unwrap();
            held.done = true;
            if let Some(waker) = held.waker.take() {
                waker.wake();
            }
        });
        let value = block_on(std::future::poll_fn(|context| {
            let mut held = shared.lock().unwrap();
            if held.done {
                Poll::Ready(7)
            } else {
                held.waker = Some(context.waker().clone());
                Poll::Pending
            }
        }));
        assert_eq!(value, 7);
    }
}
