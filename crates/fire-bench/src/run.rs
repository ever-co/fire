// SPDX-License-Identifier: Apache-2.0
//! The benchmark entry (spec F06, D-F06-28): the profile's tests, sent through the endpoint
//! as a client would send them.

use fire_types::bench::{Absent, RequestSample, ServerShare, TestRecord};
use fire_types::endpoint::RequestTiming;
use fire_types::kb::bench::{BenchProfile, BenchTest, TestKind};
use fire_types::service::Route;
use serde_json::json;

use crate::client::{Limits, Seen, Through, ask};
use crate::kinds::{self, Inputs};

/// Runs the tests of `profile` against the endpoint `through`, each as often as the profile
/// says after as many unmeasured runs as it says, and gives one record per test, in the
/// profile's order.
///
/// `timings` is the endpoint's own account of the requests it served (`Router::timings()`):
/// after each request the newest entry is read for Fire's share of it and for the token
/// counts of the engine's own `usage`. Three sources stand beside each other in a sample and
/// are never mixed: the client's times, the engine's counts, the server's times.
///
/// A test that is not a request — the time an instance took to load is its start's — has no
/// sample and says so. A request that fails is kept as a sample with what came back. A test of
/// a kind this build does not measure for the profile's slot is `TEST_NOT_BUILT` (spec F06,
/// D-F06-64, D-F06-83); a test of another slot than text is [`kinds`]'s.
pub fn benchmark(
    through: &Through<'_>,
    profile: &BenchProfile,
    inputs: &Inputs<'_>,
    timings: &dyn Fn() -> Vec<RequestTiming>,
    limits: &Limits,
) -> Vec<TestRecord> {
    profile
        .tests
        .iter()
        .map(|test| one(through, profile, *test, inputs, timings, limits))
        .collect()
}

fn one(
    through: &Through<'_>,
    profile: &BenchProfile,
    test: BenchTest,
    inputs: &Inputs<'_>,
    timings: &dyn Fn() -> Vec<RequestTiming>,
    limits: &Limits,
) -> TestRecord {
    if !test.test.measured_for(profile.slot) {
        return without_request(test, Absent::TestNotBuilt);
    }
    // What the test asks for: a prompt of a stated length, an answer of a stated length.
    let (prompt_tokens, answer_tokens, asked) = match test.test {
        TestKind::Ttft => (test.prompt_tokens, None, test.prompt_tokens),
        TestKind::Pp => (test.tokens, None, test.tokens),
        TestKind::Tg => (test.prompt_tokens, test.tokens, test.tokens),
        TestKind::Load => return without_request(test, Absent::NotARequest),
        _ => return kinds::one(through, profile, test, inputs, timings, limits),
    };
    let (prompt, sent_is_estimate) = inputs.sizing.cut(prompt_tokens);
    let body = request_body(through.model, prompt, answer_tokens);

    for _ in 0..profile.warmup {
        let _ = ask(through, &body, limits);
    }
    // A request the bound ended ends the test: the next would be ended the same way.
    let mut samples: Vec<RequestSample> = Vec::new();
    let mut events: Vec<bool> = Vec::new();
    for _ in 0..profile.repetitions {
        let seen = ask(through, &body, limits);
        events.push(seen.events);
        let measured = sample(&seen, timings);
        let cut = measured.cut == Some(true);
        samples.push(measured);
        if cut {
            break;
        }
    }
    let absent = absent(test.test, &samples, &events);
    TestRecord {
        test: test.test,
        asked_tokens: asked,
        sent_is_estimate,
        samples,
        clip_ms: None,
        absent,
    }
}

/// The body of one request: the prompt, streamed, and **always a bound on the answer**.
///
/// A test that measures a prompt — the time to the first token, or how fast a prompt is read —
/// asks for one token: what comes after it is not measured, and a model that thinks before it
/// answers would otherwise write until it stops by itself. On the first real run a `ttft`
/// request without a bound was still generating at 2 772 tokens an hour later. A test that
/// measures generation asks for the number of tokens it states.
///
/// **And it asks for the engine's own counts.** A stream carries `usage` only when the client
/// asks for it (`stream_options.include_usage`), as the endpoint's contract has it; the real
/// engine of the first path sends none otherwise, and every speed a record states is the
/// engine's count over the time Fire measured. The stand-in sent it unasked, so the second
/// real run was the first to show a record with no count at all.
pub(crate) fn request_body(model: &str, prompt: &str, answer_tokens: Option<u64>) -> Vec<u8> {
    let request = json!({
        "model": model,
        "messages": [{ "role": "user", "content": prompt }],
        "stream": true,
        "stream_options": { "include_usage": true },
        "max_tokens": answer_tokens.unwrap_or(1).max(1),
    });
    // A request of fixed strings and one number always serialises.
    serde_json::to_vec(&request).unwrap_or_default()
}

const fn without_request(test: BenchTest, absent: Absent) -> TestRecord {
    TestRecord {
        test: test.test,
        asked_tokens: None,
        sent_is_estimate: false,
        samples: Vec::new(),
        clip_ms: None,
        absent: Some(absent),
    }
}

/// One repetition: what the client saw, with the endpoint's newest timing of a streamed
/// chat request beside it.
fn sample(seen: &Seen, timings: &dyn Fn() -> Vec<RequestTiming>) -> RequestSample {
    let millis = |time: std::time::Duration| u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
    let timing = seen.status.and_then(|status| {
        timings()
            .into_iter()
            .rev()
            .find(|timing| timing.route == Some(Route::Chat) && timing.stream)
            .filter(|timing| timing.status == status)
    });
    if seen.cut {
        // What was seen before the bound is not a measurement of a whole answer.
        return RequestSample {
            status: seen.status,
            first_byte_ms: None,
            stream_ms: None,
            answer_us: None,
            audio_us: None,
            prompt_tokens: None,
            completion_tokens: None,
            server: None,
            cut: Some(true),
        };
    }
    RequestSample {
        cut: None,
        status: seen.status,
        first_byte_ms: seen.first_byte.map(millis),
        stream_ms: seen.stream.map(millis),
        answer_us: seen
            .answer
            .map(|time| u64::try_from(time.as_micros()).unwrap_or(u64::MAX)),
        audio_us: None,
        prompt_tokens: timing.as_ref().and_then(|timing| timing.prompt_tokens),
        completion_tokens: timing.as_ref().and_then(|timing| timing.completion_tokens),
        server: timing.map(|timing| ServerShare {
            in_flight: timing.in_flight,
            queued_ms: timing.queued_ms,
            upstream_first_byte_ms: timing.upstream_first_byte_ms,
            total_ms: timing.total_ms,
        }),
    }
}

/// Why a test has no figure, when it has none: the first reason that applies to any of its
/// repetitions. `events` says, for each sample, whether its answer was a stream of events.
///
/// Generation is timed over the stream (D-F06-35), so an answer that was not a stream has no
/// time to divide by (`NO_STREAM`), and a stream whose first byte and last reached the client
/// within the millisecond it is timed in has one too short to measure (`TOO_SHORT`, D-F06-50).
/// Neither is a figure, and the two are not the same: the first is the engine's way of
/// answering, the second a short answer or a client that read all of it at once.
fn absent(test: TestKind, samples: &[RequestSample], events: &[bool]) -> Option<Absent> {
    if samples.iter().any(|sample| sample.cut == Some(true)) {
        return Some(Absent::Cut);
    }
    let answered =
        |sample: &RequestSample| sample.status == Some(200) && sample.first_byte_ms.is_some();
    if samples.is_empty() || !samples.iter().all(answered) {
        return Some(Absent::RequestFailed);
    }
    match test {
        TestKind::Pp if samples.iter().any(|sample| sample.prompt_tokens.is_none()) => {
            Some(Absent::NoUsage)
        }
        TestKind::Tg
            if samples
                .iter()
                .any(|sample| sample.completion_tokens.is_none()) =>
        {
            Some(Absent::NoUsage)
        }
        TestKind::Tg if events.len() != samples.len() || !events.iter().all(|stream| *stream) => {
            Some(Absent::NoStream)
        }
        TestKind::Tg
            if samples
                .iter()
                .any(|sample| sample.stream_ms.is_none_or(|ms| ms == 0)) =>
        {
            Some(Absent::TooShort)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(body: &[u8]) -> serde_json::Value {
        serde_json::from_slice::<serde_json::Value>(body).unwrap()["max_tokens"].clone()
    }

    #[test]
    fn every_request_bounds_its_answer() {
        // A test of a prompt asks for one token; a test of generation for what it states.
        assert_eq!(asked(&request_body("m", "p", None)), json!(1));
        assert_eq!(asked(&request_body("m", "p", Some(64))), json!(64));
        assert_eq!(asked(&request_body("m", "p", Some(0))), json!(1));
    }

    fn answered(stream_ms: u64) -> RequestSample {
        RequestSample {
            status: Some(200),
            first_byte_ms: Some(40),
            stream_ms: Some(stream_ms),
            answer_us: None,
            audio_us: None,
            prompt_tokens: Some(4),
            completion_tokens: Some(3),
            server: None,
            cut: None,
        }
    }

    #[test]
    fn a_stream_too_short_to_time_is_not_an_answer_that_did_not_stream() {
        let timed = [answered(12), answered(9)];
        assert_eq!(absent(TestKind::Tg, &timed, &[true, true]), None);
        // A stream of events whose first and last byte the client saw within one millisecond:
        // there is a stream, too short to measure.
        let short = [answered(12), answered(0)];
        assert_eq!(
            absent(TestKind::Tg, &short, &[true, true]),
            Some(Absent::TooShort)
        );
        // An answer that was not a stream has no time to divide by, however it arrived.
        assert_eq!(
            absent(TestKind::Tg, &timed, &[true, false]),
            Some(Absent::NoStream)
        );
        assert_eq!(
            absent(TestKind::Tg, &short, &[false, false]),
            Some(Absent::NoStream)
        );
        // A test of a prompt is not timed over the stream.
        assert_eq!(absent(TestKind::Ttft, &short, &[false, false]), None);
        // The engine's count is asked first: with none there is nothing to divide.
        let uncounted = [RequestSample {
            completion_tokens: None,
            ..answered(0)
        }];
        assert_eq!(
            absent(TestKind::Tg, &uncounted, &[false]),
            Some(Absent::NoUsage)
        );
    }

    #[test]
    fn every_request_asks_for_the_engines_own_counts() {
        let body: serde_json::Value =
            serde_json::from_slice(&request_body("m", "p", Some(64))).unwrap();
        assert_eq!(body["stream_options"]["include_usage"], json!(true));
    }
}
