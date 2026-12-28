// SPDX-License-Identifier: Apache-2.0
//! The envelopes, the preview and the sender (spec F18, D-F18-13 … D-F18-15).
//!
//! **The preview is the exact bytes.** [`preview`] makes, for each envelope the next send would
//! post, the body as the string that would be sent and its SHA-256; [`send`] posts those same
//! strings, so what a person reads is what leaves. After an exchange the [`Receipt`] keeps the
//! string, its digest, the records it carried, the status and the ingest's answer.

use std::collections::BTreeMap;

use fire_state::{StateDir, StateError, StateLock};
use fire_types::bench::BenchRecord;
use fire_types::telemetry::{
    ExchangedRecord, NotSharedRecord, PreviewEnvelope, Receipt, SHARE_ROWS_MAX, SHARE_SCHEMA,
    SendFailure, ShareAnswer, ShareEnvelope, ShareKb, SharePreview, ShareRefusal, ShareRow,
    SharedState,
};
use fire_types::{Channel, Sharing, Timestamp};
use sha2::{Digest, Sha256};

use super::eligible;
use super::facts::ReleaseFacts;
use super::receipts;
use super::scrub::{self, hex};
use crate::day;

/// The ingest's address compiled into each channel's builds (D-F18-15, D-F18-21). **None is open
/// yet**: the hosts and their exemption from the password gate are not chosen, so until then a real
/// Fire sends nothing and says so (`INGEST_NOT_OPEN`).
pub const COMPILED_INGEST: [(Channel, Option<&str>); 3] = [
    (Channel::Stable, None),
    (Channel::Beta, None),
    (Channel::Edge, None),
];

/// The path rows are posted to, under an ingest's address.
pub const ROWS_PATH: &str = "/v1/rows";

/// Where rows are sent (D-F18-15): the address compiled in for `channel`, or — in a build that
/// is not a release build only — the one `config.json` names, for a local ingest in tests and
/// demos. HTTPS only, except a loopback address in such a build.
pub fn endpoint(
    channel: Channel,
    release_build: bool,
    configured: Option<&str>,
) -> Result<String, SendFailure> {
    if !release_build && let Some(url) = configured {
        let loopback = ["http://127.0.0.1:", "http://[::1]:", "http://localhost:"]
            .iter()
            .any(|prefix| url.starts_with(prefix));
        return if url.starts_with("https://") || loopback {
            Ok(url.trim_end_matches('/').to_owned())
        } else {
            Err(SendFailure::ConnectionNotSecured)
        };
    }
    COMPILED_INGEST
        .iter()
        .find(|(of, _)| *of == channel)
        .and_then(|(_, url)| *url)
        .map(str::to_owned)
        .ok_or(SendFailure::IngestNotOpen)
}

/// What the ingest answered, as the transport read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The HTTP status.
    pub status: u16,
    /// The body, capped by the transport.
    pub body: Vec<u8>,
    /// `Retry-After`, in seconds. `None`: not stated.
    pub retry_after_s: Option<u64>,
}

/// What posts one body: over `fire-net` in Fire, a recording fake in the tests. The request
/// carries `Content-Type: application/json`, `User-Agent: ever-fire`, and nothing else of the
/// machine: no cookie, no identifier.
pub trait ShareTransport {
    /// Posts `body` to `url`.
    fn post(&self, url: &str, body: &str) -> Result<Answer, SendFailure>;
}

/// A record that will be sent, scrubbed.
#[derive(Debug, Clone, PartialEq)]
pub struct Queued {
    /// The record.
    pub record_id: String,
    /// When it was recorded.
    pub recorded_at: Timestamp,
    /// The release it was made under.
    pub kb: ShareKb,
    /// Its row, as it leaves.
    pub row: ShareRow,
    /// The flags the scrub dropped.
    pub dropped_flags: Vec<String>,
}

/// The queue: what the next send would post, and what it would not and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Queue {
    /// The records that would be sent, oldest first.
    pub queued: Vec<Queued>,
    /// The records that would not, newest first.
    pub not_shared: Vec<NotSharedRecord>,
}

/// Judges and scrubs every record of `bench/results.jsonl` (`records`, oldest first).
pub fn queue(
    records: &[BenchRecord],
    sharing: &Sharing,
    facts: &dyn ReleaseFacts,
    state: &SharedState,
    now: Timestamp,
) -> Queue {
    let mut queued = Vec::new();
    let mut not_shared = Vec::new();
    for record in records {
        let judged = eligible::judge(record, sharing, facts, state, now)
            .and_then(|row| scrub::scrub(row, facts));
        match (judged, record.kb) {
            (Ok(scrubbed), Some(kb)) => queued.push(Queued {
                record_id: record.record_id.clone(),
                recorded_at: record.at,
                kb: ShareKb {
                    channel: kb.channel,
                    release: kb.release,
                },
                row: scrubbed.row,
                dropped_flags: scrubbed.dropped_flags,
            }),
            (Ok(_), None) => not_shared.push(NotSharedRecord {
                record_id: record.record_id.clone(),
                at: record.at,
                code: fire_types::telemetry::NotShared::ReleaseNotStated,
            }),
            (Err(code), _) => not_shared.push(NotSharedRecord {
                record_id: record.record_id.clone(),
                at: record.at,
                code,
            }),
        }
    }
    not_shared.reverse();
    Queue { queued, not_shared }
}

/// The SHA-256 of `body`'s bytes, lower-case hexadecimal.
pub fn body_sha256(body: &str) -> String {
    hex(&Sha256::digest(body.as_bytes()))
}

/// The envelopes the next send would post, as the exact strings (D-F18-14): one per release the
/// queued rows were made with, at most [`SHARE_ROWS_MAX`] rows each, in the order the releases
/// were first met.
pub fn preview(queue: &Queue) -> SharePreview {
    let mut releases: Vec<ShareKb> = Vec::new();
    for queued in &queue.queued {
        if !releases.contains(&queued.kb) {
            releases.push(queued.kb);
        }
    }
    let mut envelopes = Vec::new();
    for kb in releases {
        let of: Vec<&Queued> = queue
            .queued
            .iter()
            .filter(|queued| queued.kb == kb)
            .collect();
        for chunk in of.chunks(SHARE_ROWS_MAX) {
            let envelope = ShareEnvelope {
                schema: SHARE_SCHEMA.to_owned(),
                kb,
                rows: chunk.iter().map(|queued| queued.row.clone()).collect(),
            };
            let Ok(body) = serde_json::to_string(&envelope) else {
                continue;
            };
            envelopes.push(PreviewEnvelope {
                kb,
                body_sha256: body_sha256(&body),
                body,
                records: chunk
                    .iter()
                    .map(|queued| queued.record_id.clone())
                    .collect(),
                dropped_flags: chunk
                    .iter()
                    .flat_map(|queued| {
                        queued
                            .dropped_flags
                            .iter()
                            .map(move |flag| format!("{}: {flag}", queued.record_id))
                    })
                    .collect(),
            });
        }
    }
    SharePreview {
        envelopes,
        not_shared: queue.not_shared.clone(),
    }
}

/// What one send did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sent {
    /// The receipts kept, one per exchange that ended.
    pub receipts: Vec<Receipt>,
    /// Why it stopped early. `None`: every envelope was exchanged.
    pub failure: Option<SendFailure>,
}

/// The pause after `failures` failures in a row: one hour, doubling, at most one day.
pub fn back_off_ms(failures: u32) -> i128 {
    let doublings = failures.saturating_sub(1).min(5);
    (day::HOUR_MS << doublings).min(day::DAY_MS)
}

/// Posts every envelope of `preview` to `endpoint` through `transport`, keeps a receipt of each
/// exchange that ended, and updates the sender's state. A transient failure leaves no receipt
/// and the rows stay queued; the back-off doubles.
pub fn send(
    dir: &StateDir,
    lock: &StateLock,
    transport: &dyn ShareTransport,
    endpoint: &str,
    preview: &SharePreview,
    recorded: &BTreeMap<String, Timestamp>,
    now: Timestamp,
) -> Result<Sent, StateError> {
    let mut state = receipts::state(dir)?;
    state.last_attempt = Some(now);
    let url = format!("{}{ROWS_PATH}", endpoint.trim_end_matches('/'));
    let mut sent = Sent::default();
    let mut refused = false;
    for envelope in &preview.envelopes {
        let answer = match transport.post(&url, &envelope.body) {
            Ok(answer) => answer,
            Err(failure) => {
                sent.failure = Some(failure);
                break;
            }
        };
        let mut receipt = Receipt {
            receipt_id: format!("rct_{}", &envelope.body_sha256[..16]),
            at: now,
            endpoint: url.clone(),
            body: envelope.body.clone(),
            body_sha256: envelope.body_sha256.clone(),
            records: envelope.records.clone(),
            status: answer.status,
            answer: None,
            refused: None,
        };
        match answer.status {
            200 => {
                let Ok(read) = serde_json::from_slice::<ShareAnswer>(&answer.body) else {
                    sent.failure = Some(SendFailure::HttpStatus);
                    break;
                };
                remember(&mut state, envelope, &read, recorded);
                receipt.answer = Some(read);
            }
            400 | 413 => {
                let Ok(read) = serde_json::from_slice::<ShareRefusal>(&answer.body) else {
                    sent.failure = Some(SendFailure::HttpStatus);
                    break;
                };
                // The whole envelope was refused: an exchange that ended, kept as a receipt;
                // its rows stay queued, and the next try waits as after a failure.
                receipt.refused = Some(read.error.code);
                refused = true;
            }
            429 => {
                sent.failure = Some(SendFailure::IngestRateLimited);
                if let Some(seconds) = answer.retry_after_s {
                    state.next_attempt = day::shifted(now, i128::from(seconds) * 1000);
                }
                break;
            }
            503 => {
                sent.failure = Some(SendFailure::IngestUnavailable);
                break;
            }
            _ => {
                sent.failure = Some(SendFailure::HttpStatus);
                break;
            }
        }
        receipts::keep(dir, lock, &receipt)?;
        sent.receipts.push(receipt);
    }
    if sent.failure.is_some() || refused {
        state.failures = state.failures.saturating_add(1);
        state.last_failure = sent.failure;
        let wait = day::shifted(now, back_off_ms(state.failures));
        state.next_attempt = state.next_attempt.max(wait);
    } else {
        state.failures = 0;
        state.last_failure = None;
        state.next_attempt = day::shifted(now, day::HOUR_MS);
    }
    receipts::save(dir, lock, &state, now)?;
    Ok(sent)
}

/// Puts what the ingest said of each row into the sender's state: accepted, or refused for good
/// (every per-row code is one that will not change, D-F18-14).
fn remember(
    state: &mut SharedState,
    envelope: &PreviewEnvelope,
    answer: &ShareAnswer,
    recorded: &BTreeMap<String, Timestamp>,
) {
    let mut put = |index: u32, row_id: Option<String>, refused| {
        let Some(record_id) = usize::try_from(index)
            .ok()
            .and_then(|index| envelope.records.get(index))
        else {
            return;
        };
        let Some(recorded_at) = recorded.get(record_id).copied() else {
            return;
        };
        if state
            .exchanged
            .iter()
            .any(|done| done.record_id == *record_id)
        {
            return;
        }
        state.exchanged.push(ExchangedRecord {
            record_id: record_id.clone(),
            recorded_at,
            row_id,
            refused,
        });
    };
    for accepted in &answer.accepted {
        put(accepted.index, Some(accepted.row_id.clone()), None);
    }
    for rejected in &answer.rejected {
        put(rejected.index, None, Some(rejected.code));
    }
}

/// When the records of `queue` were recorded, by id: what [`send`] keeps of each.
pub fn recorded_at(queue: &Queue) -> BTreeMap<String, Timestamp> {
    queue
        .queued
        .iter()
        .map(|queued| (queued.record_id.clone(), queued.recorded_at))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_loopback_or_https_ingest_is_named_and_only_by_a_development_build() {
        assert_eq!(
            endpoint(Channel::Edge, false, Some("http://127.0.0.1:9000/")),
            Ok("http://127.0.0.1:9000".to_owned())
        );
        assert_eq!(
            endpoint(Channel::Edge, false, Some("http://ingest.example:80")),
            Err(SendFailure::ConnectionNotSecured)
        );
        // A release build never reads the setting; and no channel has an ingest open yet.
        assert_eq!(
            endpoint(Channel::Stable, true, Some("http://127.0.0.1:9000")),
            Err(SendFailure::IngestNotOpen)
        );
        assert_eq!(
            endpoint(Channel::Edge, false, None),
            Err(SendFailure::IngestNotOpen)
        );
    }

    #[test]
    fn the_back_off_doubles_from_an_hour_to_a_day() {
        assert_eq!(back_off_ms(1), day::HOUR_MS);
        assert_eq!(back_off_ms(2), 2 * day::HOUR_MS);
        assert_eq!(back_off_ms(5), 16 * day::HOUR_MS);
        assert_eq!(back_off_ms(6), day::DAY_MS);
        assert_eq!(back_off_ms(40), day::DAY_MS);
    }
}
