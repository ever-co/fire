// SPDX-License-Identifier: Apache-2.0
//! Collecting facts, missing facts and warnings while the readers run (spec F02, D-F02-3).
//!
//! A reader never writes a value without saying where it came from, and never leaves a field
//! `null` without saying why. Both happen in one call, so a field and its provenance entry cannot
//! drift apart.

use std::collections::{BTreeSet, HashSet};

use fire_types::facts::{
    Confidence, FactSource, Provenance, Source, UnknownFact, UnknownReason, Warning, WarningCode,
};

/// Runs `work` on a helper thread and gives up on it after `budget`.
///
/// A reader that talks to a device can block in the driver. The probe may wait for a budget and
/// no longer; a late thread is left to finish by itself, because killing a thread inside a driver
/// call is how a process corrupts itself (spec F02, plan.md "Budgets").
pub fn with_timeout<T, F>(budget: std::time::Duration, work: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    start(work)?.by(std::time::Instant::now() + budget)
}

/// A reader running on a helper thread, whose answer is taken by a deadline.
///
/// Several readers that may each block in a driver are started together and then waited for
/// against one deadline, so the probe waits for the slowest of them and not for their sum
/// (spec F02, D-F02-38).
#[derive(Debug)]
pub struct Pending<T>(std::sync::mpsc::Receiver<T>);

impl<T> Pending<T> {
    /// The answer, if it arrives by `deadline`. A late reader is left to finish by itself.
    pub fn by(self, deadline: std::time::Instant) -> Option<T> {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        self.0.recv_timeout(left).ok()
    }
}

/// Starts `work` on a helper thread. `None` when the system would not give the probe a thread.
pub fn start<T, F>(work: F) -> Option<Pending<T>>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("fire-probe-reader".to_owned())
        .spawn(move || {
            let _ = sender.send(work());
        })
        .ok()?;
    Some(Pending(receiver))
}

/// Everything the readers reported that does not belong to one block.
#[derive(Debug, Default)]
pub struct Collector {
    unknown: Vec<UnknownFact>,
    warnings: Vec<Warning>,
}

impl Collector {
    /// A collector with nothing in it.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records that `fact` (a dotted path from the root of the document) is `null`.
    pub fn unknown(&mut self, fact: impl Into<String>, reason: UnknownReason) {
        self.unknown.push(UnknownFact::new(fact, reason));
    }

    /// Records a missing fact with a sentence for a person.
    pub fn unknown_detailed(
        &mut self,
        fact: impl Into<String>,
        reason: UnknownReason,
        detail: impl Into<String>,
    ) {
        self.unknown
            .push(UnknownFact::detailed(fact, reason, detail));
    }

    /// Records that `fact`, which an earlier pass reported missing, has since been answered.
    ///
    /// The facts pass runs at every depth and marks the measured fields `NotMeasured`, which is
    /// the truth at `fast` depth. When `full` then measures one of them, that earlier entry has
    /// to go: a document that carries a value and still lists the field among its missing facts
    /// contradicts itself, and the two passes cannot see each other's work any other way
    /// (spec F02, A-F02-3).
    pub fn answered(&mut self, fact: &str) {
        self.unknown.retain(|entry| entry.fact != fact);
    }

    /// Records a coded warning.
    pub fn warn(&mut self, warning: Warning) {
        self.warnings.push(warning);
    }

    /// Records a coded warning with no device and no detail.
    pub fn warn_code(&mut self, code: WarningCode) {
        self.warnings.push(Warning::new(code));
    }

    /// Takes everything a block's [`FactLog`] gathered and returns its provenance map.
    pub fn absorb(&mut self, log: FactLog) -> Provenance {
        self.unknown.extend(log.unknown);
        self.warnings.extend(log.warnings);
        log.provenance
    }

    /// The missing facts and the warnings, each without repeats, in the order they were first
    /// reported. One `null` field has exactly one entry (spec F02, A-F02-3).
    pub fn finish(self) -> (Vec<UnknownFact>, Vec<Warning>) {
        let mut seen = BTreeSet::new();
        let mut unknown = Vec::with_capacity(self.unknown.len());
        for fact in self.unknown {
            if seen.insert(fact.fact.clone()) {
                unknown.push(fact);
            }
        }
        let mut seen = HashSet::new();
        let mut warnings = Vec::with_capacity(self.warnings.len());
        for warning in self.warnings {
            let key = (
                warning.code,
                warning.device_id.clone(),
                warning.detail.clone(),
            );
            if seen.insert(key) {
                warnings.push(warning);
            }
        }
        (unknown, warnings)
    }
}

/// What one block of the document gathered: its provenance map, the facts it could not read, and
/// the warnings it raised.
///
/// `prefix` is the block's path from the root (`os`, `gpus[0]`); provenance keys are relative to
/// the block, missing facts are recorded with the full path.
#[derive(Debug)]
pub struct FactLog {
    prefix: String,
    provenance: Provenance,
    unknown: Vec<UnknownFact>,
    warnings: Vec<Warning>,
}

impl FactLog {
    /// A log for the block at `prefix`.
    pub fn new(prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
            provenance: Provenance::new(),
            unknown: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// Records where a field's value came from. Use [`FactLog::put`] where the value is optional.
    pub fn got(&mut self, field: &str, source: Source, confidence: Confidence) {
        self.provenance
            .insert(field.to_owned(), FactSource::new(source, confidence));
    }

    /// Takes back a field's provenance, for a value a later step found it could not trust and
    /// set to `null`; the caller records why with [`FactLog::missing`].
    pub fn forget(&mut self, field: &str) {
        self.provenance.remove(field);
    }

    /// Records that a field is `null`, and why.
    pub fn missing(&mut self, field: &str, reason: UnknownReason) {
        self.unknown
            .push(UnknownFact::new(self.path(field), reason));
    }

    /// Records that a field is `null`, with a sentence for a person.
    pub fn missing_detailed(&mut self, field: &str, reason: UnknownReason, detail: &str) {
        self.unknown
            .push(UnknownFact::detailed(self.path(field), reason, detail));
    }

    /// Records every field of `fields` as `null` for the same reason.
    pub fn all_missing(&mut self, fields: &[&str], reason: UnknownReason) {
        for field in fields {
            self.missing(field, reason);
        }
    }

    /// Raises a warning from inside a block.
    pub fn warn(&mut self, warning: Warning) {
        self.warnings.push(warning);
    }

    /// Writes `value` into `slot`: provenance when it is there, a missing-fact entry when it is
    /// not. The one call every reader uses, so the two can never disagree.
    pub fn put<T>(
        &mut self,
        field: &str,
        slot: &mut Option<T>,
        value: Option<T>,
        source: Source,
        confidence: Confidence,
        missing: UnknownReason,
    ) {
        match value {
            Some(value) => {
                *slot = Some(value);
                self.got(field, source, confidence);
            }
            None => self.missing(field, missing),
        }
    }

    /// [`FactLog::put`] for a fact an interface is authoritative for, missing because the
    /// interface did not answer.
    pub fn put_api<T>(&mut self, field: &str, slot: &mut Option<T>, value: Option<T>) {
        self.put(
            field,
            slot,
            value,
            Source::Api,
            Confidence::High,
            UnknownReason::ApiFailed,
        );
    }

    /// Records a value that is certainly right because it is not read at all: a compile-time
    /// constant, or something computed from facts already in the document.
    pub fn derived(&mut self, field: &str) {
        self.got(field, Source::Derived, Confidence::High);
    }

    /// The full path of a field from the root of the document.
    pub fn path(&self, field: &str) -> String {
        if self.prefix.is_empty() {
            field.to_owned()
        } else {
            format!("{}.{field}", self.prefix)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_records_its_provenance_and_a_missing_one_records_its_reason() {
        let mut log = FactLog::new("memory");
        let mut total: Option<u64> = None;
        let mut kind: Option<String> = None;
        log.put_api("total_bytes", &mut total, Some(17));
        log.put(
            "kind",
            &mut kind,
            None,
            Source::Firmware,
            Confidence::High,
            UnknownReason::NeedsAdmin,
        );

        assert_eq!(total, Some(17));
        assert_eq!(kind, None);
        assert_eq!(log.provenance["total_bytes"].source, Source::Api);
        assert!(!log.provenance.contains_key("kind"));

        let mut collector = Collector::new();
        let provenance = collector.absorb(log);
        assert_eq!(provenance.len(), 1);
        let (unknown, _) = collector.finish();
        assert_eq!(unknown.len(), 1);
        assert_eq!(unknown[0].fact, "memory.kind");
        assert_eq!(unknown[0].reason, UnknownReason::NeedsAdmin);
    }

    #[test]
    fn a_nested_block_keeps_block_relative_provenance_and_a_full_path_for_the_unknown() {
        let mut log = FactLog::new("gpus[0]");
        log.got("compute.cuda_cc", Source::Api, Confidence::High);
        log.missing("driver.max_cuda", UnknownReason::LibraryAbsent);
        let mut collector = Collector::new();
        let provenance = collector.absorb(log);
        assert!(provenance.contains_key("compute.cuda_cc"));
        let (unknown, _) = collector.finish();
        assert_eq!(unknown[0].fact, "gpus[0].driver.max_cuda");
    }

    #[test]
    fn one_field_gets_one_entry_however_often_it_is_reported() {
        let mut collector = Collector::new();
        collector.unknown("memory.kind", UnknownReason::NeedsAdmin);
        collector.unknown("memory.kind", UnknownReason::ApiFailed);
        collector.warn_code(WarningCode::OnBattery);
        collector.warn_code(WarningCode::OnBattery);
        let (unknown, warnings) = collector.finish();
        assert_eq!(unknown.len(), 1);
        assert_eq!(unknown[0].reason, UnknownReason::NeedsAdmin);
        assert_eq!(warnings.len(), 1);
    }
}
