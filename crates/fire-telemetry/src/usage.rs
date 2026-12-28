// SPDX-License-Identifier: Apache-2.0
//! The model endpoint's requests, counted per model and minute, never kept one by one (spec
//! F18, D-F18-3).
//!
//! The endpoint hands each [`RequestTiming`] to a [`UsageSink`] (`AR-F11-40`). The sink keeps,
//! in memory, one [`ModelMinute`] per model for each minute that has not been written yet, and
//! the totals since the server started for the scrapers' counters (D-F18-6). The minute writer
//! takes the finished minutes with [`UsageSink::drain_before`]; nothing else leaves the sink.

use std::collections::BTreeMap;
use std::sync::Mutex;

use fire_types::kb::vocab::Slot;
use fire_types::telemetry::{
    Buckets, ModelMinute, SPEED_BUCKETS_TPS, StatusCounts, TIME_BUCKETS_MS,
};
use fire_types::{AnswerSource, RequestTiming, Timestamp};

use crate::buckets;
use crate::day;

/// What one model served since the server started (D-F18-6): the counters a scraper reads.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Totals {
    /// Requests, by the class of their answer.
    pub requests: StatusCounts,
    /// The prompt tokens engines stated. `None`: none stated a count.
    pub prompt_tokens: Option<u64>,
    /// The completion tokens engines stated. `None`: none stated a count.
    pub completion_tokens: Option<u64>,
    /// First byte, in [`TIME_BUCKETS_MS`], counted since start.
    pub first_byte_ms: Buckets,
    /// The sum of the first-byte times counted, in milliseconds.
    pub first_byte_sum_ms: u64,
    /// The time queued, in [`TIME_BUCKETS_MS`], counted since start.
    pub queued_ms: Buckets,
    /// The sum of the times queued, in milliseconds.
    pub queued_sum_ms: u64,
}

#[derive(Debug, Default)]
struct State {
    /// The minutes not yet written, by their first instant's milliseconds; each holds its models
    /// in the order they were first seen.
    open: BTreeMap<i128, Vec<ModelMinute>>,
    /// Since start, by model, in the order first seen.
    totals: Vec<(String, Totals)>,
}

/// The sink the endpoint hands its timings to. Cheap to share: one lock, held for a few
/// additions.
#[derive(Debug, Default)]
pub struct UsageSink {
    state: Mutex<State>,
}

impl UsageSink {
    /// An empty sink.
    pub fn new() -> Self {
        Self::default()
    }

    /// Counts one request. A request that named no configured model is not counted: usage is
    /// per model, and what a client sent is never recorded.
    pub fn record(&self, timing: &RequestTiming) {
        let Some(model) = timing.model.as_ref().map(|model| model.as_str().to_owned()) else {
            return;
        };
        let minute = day::minute_of(timing.at).unix_millis();
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let models = state.open.entry(minute).or_default();
        let at = if let Some(at) = models.iter().position(|counted| counted.model == model) {
            at
        } else {
            models.push(blank(&model));
            models.len() - 1
        };
        if let Some(counted) = models.get_mut(at) {
            add_to_minute(counted, timing);
        }
        let at = if let Some(at) = state.totals.iter().position(|(of, _)| *of == model) {
            at
        } else {
            state.totals.push((model, Totals::default()));
            state.totals.len() - 1
        };
        if let Some((_, totals)) = state.totals.get_mut(at) {
            add_to_totals(totals, timing);
        }
    }

    /// Takes every minute that began before `before`, oldest first: what the minute writer
    /// writes. A timing of a minute already taken starts that minute again; it is never lost.
    pub fn drain_before(&self, before: Timestamp) -> Vec<(Timestamp, Vec<ModelMinute>)> {
        let cut = day::minute_of(before).unix_millis();
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let later = state.open.split_off(&cut);
        let taken = std::mem::replace(&mut state.open, later);
        taken
            .into_iter()
            .filter_map(|(millis, models)| Some((day::moment(millis)?, models)))
            .collect()
    }

    /// What each model served since start, in the order the models were first seen.
    pub fn totals(&self) -> Vec<(String, Totals)> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .totals
            .clone()
    }
}

/// A model's minute with nothing counted yet.
pub fn blank(model: &str) -> ModelMinute {
    ModelMinute {
        model: model.to_owned(),
        requests: StatusCounts::default(),
        prompt_tokens: None,
        completion_tokens: None,
        in_flight_max: None,
        first_byte_ms: buckets::empty(&TIME_BUCKETS_MS),
        queued_ms: buckets::empty(&TIME_BUCKETS_MS),
        generation_tps: buckets::empty(&SPEED_BUCKETS_TPS),
    }
}

/// Adds `more` into `into`, both of one model: what a day's usage sums (D-F18-23).
pub fn merge(into: &mut ModelMinute, more: &ModelMinute) {
    into.requests.ok += more.requests.ok;
    into.requests.client += more.requests.client;
    into.requests.server += more.requests.server;
    into.requests.upstream += more.requests.upstream;
    into.prompt_tokens = sum(into.prompt_tokens, more.prompt_tokens);
    into.completion_tokens = sum(into.completion_tokens, more.completion_tokens);
    into.in_flight_max = into.in_flight_max.max(more.in_flight_max);
    buckets::add(&mut into.first_byte_ms, &more.first_byte_ms);
    buckets::add(&mut into.queued_ms, &more.queued_ms);
    buckets::add(&mut into.generation_tps, &more.generation_tps);
}

/// Every request of a minute, whatever its class.
pub const fn requests(counts: &StatusCounts) -> u64 {
    counts.ok + counts.client + counts.server + counts.upstream
}

/// The requests that were not answered as asked: `4xx`, `5xx` and the engine's own errors.
pub const fn errors(counts: &StatusCounts) -> u64 {
    counts.client + counts.server + counts.upstream
}

/// Two sums of stated counts: absent only when neither was stated.
fn sum(one: Option<u64>, other: Option<u64>) -> Option<u64> {
    match (one, other) {
        (None, None) => None,
        (one, other) => Some(one.unwrap_or(0) + other.unwrap_or(0)),
    }
}

/// The class a request is counted in: an answer the engine wrote with an error is `upstream`,
/// whatever its status; otherwise its status's hundred.
fn class(counts: &mut StatusCounts, timing: &RequestTiming) {
    if timing.source == AnswerSource::Engine && timing.status >= 400 {
        counts.upstream += 1;
    } else if (400..500).contains(&timing.status) {
        counts.client += 1;
    } else if timing.status >= 500 {
        counts.server += 1;
    } else {
        counts.ok += 1;
    }
}

/// The generation speed of one answer (D-F18-3): the engine's completion count over the time
/// from the engine's first byte to the last byte written. `None`: not a route that generates
/// text, or a count or a time is not stated, or the time is nought.
#[allow(clippy::cast_precision_loss)]
pub fn generation_tps(timing: &RequestTiming) -> Option<f64> {
    let route = timing.route?;
    if route.slot() != Some(Slot::Text) || timing.source != AnswerSource::Engine {
        return None;
    }
    let tokens = timing.completion_tokens?;
    let first = timing.upstream_first_byte_ms?;
    let ms = timing
        .total_ms
        .saturating_sub(timing.queued_ms)
        .saturating_sub(first)
        .saturating_sub(timing.load_wait_ms.unwrap_or(0))
        .saturating_sub(timing.convert_ms.unwrap_or(0));
    (ms > 0 && tokens > 0).then(|| tokens as f64 * 1000.0 / ms as f64)
}

#[allow(clippy::cast_precision_loss)]
fn add_to_minute(counted: &mut ModelMinute, timing: &RequestTiming) {
    class(&mut counted.requests, timing);
    counted.prompt_tokens = sum(counted.prompt_tokens, timing.prompt_tokens);
    counted.completion_tokens = sum(counted.completion_tokens, timing.completion_tokens);
    counted.in_flight_max = counted.in_flight_max.max(Some(timing.in_flight));
    if let Some(first) = timing.upstream_first_byte_ms {
        buckets::count(&mut counted.first_byte_ms, &TIME_BUCKETS_MS, first as f64);
    }
    buckets::count(
        &mut counted.queued_ms,
        &TIME_BUCKETS_MS,
        timing.queued_ms as f64,
    );
    if let Some(speed) = generation_tps(timing) {
        buckets::count(&mut counted.generation_tps, &SPEED_BUCKETS_TPS, speed);
    }
}

#[allow(clippy::cast_precision_loss)]
fn add_to_totals(totals: &mut Totals, timing: &RequestTiming) {
    class(&mut totals.requests, timing);
    totals.prompt_tokens = sum(totals.prompt_tokens, timing.prompt_tokens);
    totals.completion_tokens = sum(totals.completion_tokens, timing.completion_tokens);
    if let Some(first) = timing.upstream_first_byte_ms {
        buckets::count(&mut totals.first_byte_ms, &TIME_BUCKETS_MS, first as f64);
        totals.first_byte_sum_ms += first;
    }
    buckets::count(
        &mut totals.queued_ms,
        &TIME_BUCKETS_MS,
        timing.queued_ms as f64,
    );
    totals.queued_sum_ms += timing.queued_ms;
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used)]

    use fire_types::KbRef;
    use fire_types::endpoint::Route;

    use super::*;

    pub(crate) fn timing(at: &str, model: Option<&str>, status: u16) -> RequestTiming {
        RequestTiming {
            at: at.parse().unwrap(),
            route: Some(Route::Chat),
            model: model.map(KbRef::from),
            key_id: None,
            status,
            stream: true,
            source: AnswerSource::Engine,
            in_flight: 1,
            queued_ms: 5,
            upstream_first_byte_ms: Some(80),
            total_ms: 1_085,
            request_bytes: 100,
            response_bytes: 900,
            prompt_tokens: Some(12),
            completion_tokens: Some(40),
            load_wait_ms: None,
            convert_ms: None,
            job: None,
        }
    }

    #[test]
    fn a2_one_minute_per_minute_per_model_with_counts_sums_and_buckets() {
        let sink = UsageSink::new();
        sink.record(&timing("2026-11-16T10:00:01.000Z", Some("qwen"), 200));
        let mut busy = timing("2026-11-16T10:00:30.000Z", Some("qwen"), 200);
        busy.in_flight = 3;
        sink.record(&busy);
        // A timing with no engine counts adds to the requests and not to the tokens.
        let mut silent = timing("2026-11-16T10:00:40.000Z", Some("qwen"), 200);
        silent.prompt_tokens = None;
        silent.completion_tokens = None;
        sink.record(&silent);
        // An error the engine wrote is `upstream`; one Fire wrote is its class.
        sink.record(&timing("2026-11-16T10:00:50.000Z", Some("qwen"), 500));
        let mut refused = timing("2026-11-16T10:00:55.000Z", Some("qwen"), 404);
        refused.source = AnswerSource::Router;
        refused.upstream_first_byte_ms = None;
        sink.record(&refused);
        // Another model, and the next minute.
        sink.record(&timing("2026-11-16T10:00:59.000Z", Some("embed"), 200));
        sink.record(&timing("2026-11-16T10:01:00.000Z", Some("qwen"), 200));
        // A request that named no configured model is not counted.
        sink.record(&timing("2026-11-16T10:00:20.000Z", None, 404));

        let drained = sink.drain_before("2026-11-16T10:01:30.000Z".parse().unwrap());
        assert_eq!(drained.len(), 1, "the minute in progress stays");
        let (at, models) = &drained[0];
        assert_eq!(at.to_string(), "2026-11-16T10:00:00.000Z");
        assert_eq!(models.len(), 2);
        let qwen = &models[0];
        assert_eq!(qwen.model, "qwen");
        assert_eq!(
            qwen.requests,
            StatusCounts {
                ok: 3,
                client: 1,
                server: 0,
                upstream: 1
            }
        );
        assert_eq!(qwen.prompt_tokens, Some(12 * 4));
        assert_eq!(qwen.completion_tokens, Some(40 * 4));
        assert_eq!(qwen.in_flight_max, Some(3));
        // Four answers reached the engine, at 80 ms each: the bucket of 100 ms.
        assert_eq!(buckets::total(&qwen.first_byte_ms), 4);
        assert_eq!(qwen.first_byte_ms.0[2], 4);
        assert_eq!(buckets::total(&qwen.queued_ms), 5);
        // 40 tokens over 1085 - 5 - 80 = 1000 ms: 40 tokens per second, three answers with a
        // count (the silent one has none, the error is not generation).
        assert_eq!(buckets::total(&qwen.generation_tps), 3);
        assert_eq!(qwen.generation_tps.0[5], 3);
        assert_eq!(models[1].model, "embed");

        let totals = sink.totals();
        assert_eq!(totals[0].0, "qwen");
        assert_eq!(
            requests(&totals[0].1.requests),
            6,
            "the totals run since start"
        );
        assert_eq!(
            sink.drain_before("2026-11-16T10:01:30.000Z".parse().unwrap())
                .len(),
            0
        );
        assert_eq!(
            sink.drain_before("2026-11-16T10:02:00.000Z".parse().unwrap())
                .len(),
            1
        );
    }
}
