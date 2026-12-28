// SPDX-License-Identifier: Apache-2.0
//! Ever Fire's knowledge-base client: the trust boundary for everything Fire knows (spec F03).
//!
//! Fire has no hard-coded install logic. Which engine, which driver, which model, which flag,
//! which threshold — all of it is data in a **signed knowledge-base bundle**, and this crate is
//! the only door that data comes through. It fetches a bundle for a channel and schema major,
//! verifies it (signatures, roles, policy, freshness, anti-rollback, the archive hash, the unpack
//! limits, every file hash, nothing unlisted), unpacks it atomically through `fire-state`, and
//! serves it as typed data and as retrieval results.
//!
//! Three sentences nothing here may weaken (architecture §16.6):
//!
//! 1. **Prose is advice and is never executed.** An article's body can change what the user is
//!    told; it can never change what Fire does.
//! 2. **A recipe may only use the closed step vocabulary.** A recipe is data.
//! 3. **A recipe may only download artifacts pinned in the signed manifest.**
//!
//! So this crate fails closed: every reason a bundle can be rejected has a name, a stable code and
//! a test ([`RejectReason`]), and there is no "could not check, continue" path anywhere.

#![forbid(unsafe_code)]

pub mod archive;
pub mod candidates;
pub mod cards;
pub mod error;
pub mod facts;
pub mod hosts;
pub mod kb;
pub mod keys;
pub mod lexical;
pub mod minisign;
pub mod pattern;
pub mod predicate;
pub mod profile;
pub mod release;
pub mod retrieve;
pub mod source;
pub mod store;
pub mod sync;
#[cfg(feature = "net")]
pub mod transport;
pub mod verify;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub use archive::Limits;
pub use candidates::{Tier, TierStatus};
pub use cards::rate_best_device;
pub use error::{KbError, RejectReason, Result};
pub use facts::{ChainedFacts, FactValue, Facts, JsonFacts, MapFacts, profile_facts};
pub use fire_types::kb::TrustLevel;
pub use hosts::{HostDecision, host_allowed};
pub use kb::{Kb, Status};
pub use keys::TrustedKeys;
pub use lexical::LexicalIndex;
pub use predicate::{Context, Outcome, Truth, evaluate, holds};
pub use profile::{
    DeviceRefused, ProfileSummary, SummaryWarning, devices, summarise, summarise_on,
};
pub use release::Release;
pub use retrieve::{
    Candidates, FailureSignal, Filter, Rejection, RetrieveRequest, Retrieved, Snippet, SnippetKind,
    filter, fixes_for, guides_that_decide, retrieve,
};
pub use source::{BundleSource, DirSource, HttpTransport, NoTransport, ReleaseAssetSource};
pub use store::KbStore;
pub use sync::{KbPosture, SyncOptions, SyncOutcome, sync, verify_stored};
#[cfg(feature = "net")]
pub use transport::NetTransport;
pub use verify::{Content, Request, Verified, verify};

/// The schema majors of the knowledge base this build reads.
pub use fire_types::kb::SUPPORTED_SCHEMA_MAJORS;

/// The schema string of the newest major this build reads.
pub use fire_types::kb::KB_SCHEMA;

/// The version of Fire this crate was built as part of, for `min_fire_version`.
pub const FIRE_VERSION: &str = env!("CARGO_PKG_VERSION");
