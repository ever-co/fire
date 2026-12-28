// SPDX-License-Identifier: Apache-2.0
//! Stats sharing (spec F18, D-F18-9 … D-F18-16): the one exception to "telemetry stays local".
//!
//! Only benchmark result rows are shared, and nothing else (D-F18-9). The path of one record is:
//!
//! 1. [`eligible::judge`] — may it be shared at all: the person's switch and when it was shown,
//!    the conditions it was measured under, the release it was made with (D-F18-10, D-F18-11);
//! 2. [`scrub::scrub`] — what its row becomes before it leaves: the coarse fingerprint, the five
//!    fields the ingest fills left out, the undeclared flags dropped, precision removed, every
//!    text field checked again (D-F18-12);
//! 3. [`send::preview`] — the envelopes as the exact strings that would be sent (D-F18-14);
//! 4. [`send::send`] — those strings posted through the caller's [`ShareTransport`], and a
//!    [`fire_types::telemetry::Receipt`] kept of each exchange ([`receipts`]).

pub mod document;
pub mod eligible;
pub mod facts;
pub mod receipts;
pub mod scrub;
pub mod send;

pub use facts::{Declared, ReleaseFacts};
pub use send::{Answer, ShareTransport};
