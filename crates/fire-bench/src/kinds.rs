// SPDX-License-Identifier: Apache-2.0
//! The tests of the slots other than text (spec F06, D-F06-71, D-F06-83 … D-F06-87): each on
//! its kind's public route of the endpoint, with the public shape's members filled from the
//! profile's inputs, then the release's own members as it states them.
//!
//! Nothing here names an engine or an option of one: the routes and their members are the
//! endpoint's public shapes, and every other member is the release's.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use fire_net::loopback::LoopbackMethod;
use fire_types::bench::{Absent, RequestSample, ServerShare, TestRecord};
use fire_types::endpoint::{RequestTiming, Route};
use fire_types::kb::bench::{BenchProfile, BenchTest, TestKind};
use fire_types::kb::vocab::Slot;
use serde_json::{Map, Value};

use crate::client::{Asking, Limits, Seen, Through, exchange};
use crate::prompt::Sizing;

/// A recording or an image a profile names (`inputs.clips`), read from the verified release
/// by the caller and checked against its pin (spec F06, D-F06-87).
#[derive(Clone, Copy)]
pub struct Clip<'a> {
    /// The name the file part carries: the pin's file name, never a path of this machine.
    pub name: &'a str,
    /// The file's bytes.
    pub bytes: &'a [u8],
    /// A recording's length in seconds, as the pin states it (`media.seconds`). `None`: not
    /// stated, and a figure over it cannot be made.
    pub seconds: Option<f64>,
}

impl std::fmt::Debug for Clip<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Clip")
            .field("bytes", &self.bytes.len())
            .field("seconds", &self.seconds)
            .finish_non_exhaustive()
    }
}

/// What a profile's tests are fed, and what the release adds to every request.
#[derive(Debug, Clone)]
pub struct Inputs<'a> {
    /// The profile's prompt file, and the release's estimator of tokens.
    pub sizing: Sizing<'a>,
    /// The profile's first clip. `None`: it names none, or the release does not ship it as its
    /// pin names it.
    pub clip: Option<Clip<'a>>,
    /// The members the release adds to each request: the profile's `request`, then the model
    /// entry's `serving.request` (D-F06-83). A member that names one Fire writes is not applied.
    pub request: BTreeMap<String, Value>,
    /// The size an image or a video is asked at, `"<width>x<height>"` of the entry's `serving`
    /// (D-F06-84). `None`: the entry states none, and none is asked.
    pub size: Option<String>,
}

impl<'a> Inputs<'a> {
    /// The inputs of a profile of text: its prompt alone.
    pub fn of_prompt(sizing: Sizing<'a>) -> Self {
        Self {
            sizing,
            clip: None,
            request: BTreeMap::new(),
            size: None,
        }
    }

    /// The prompt file's paragraphs, each trimmed, the empty ones left out.
    fn paragraphs(&self) -> Vec<&'a str> {
        self.sizing
            .prompt
            .split("\n\n")
            .map(str::trim)
            .filter(|paragraph| !paragraph.is_empty())
            .collect()
    }
}

/// One request of a test, as it is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Built {
    /// The route of the endpoint it is sent on.
    pub(crate) route: Route,
    /// The body.
    pub(crate) body: Vec<u8>,
    /// Its media type.
    pub(crate) content_type: String,
}

/// The members a form's boundary is tried with, before a counter is added to it.
const BOUNDARY: &str = "fire-bench-form";

/// The body of one test of `kind`, for the model `model` of a profile of `slot`. `Err`: the
/// input it needs is not given (`NO_INPUT`), or this build has no such test for the slot
/// (`TEST_NOT_BUILT`).
pub(crate) fn build(
    slot: Slot,
    kind: TestKind,
    model: &str,
    inputs: &Inputs<'_>,
) -> Result<Built, Absent> {
    let paragraphs = inputs.paragraphs();
    let first = paragraphs.first().copied();
    let mut members = Map::new();
    members.insert("model".to_owned(), Value::from(model));
    let route = match (kind, slot) {
        (TestKind::EmbTps, Slot::Rerank) => {
            let (query, documents) = paragraphs.split_first().ok_or(Absent::NoInput)?;
            if documents.is_empty() {
                return Err(Absent::NoInput);
            }
            members.insert("query".to_owned(), Value::from(*query));
            members.insert("documents".to_owned(), Value::from(documents.to_vec()));
            Route::Rerank
        }
        (TestKind::EmbTps, _) => {
            if paragraphs.is_empty() {
                return Err(Absent::NoInput);
            }
            members.insert("input".to_owned(), Value::from(paragraphs.clone()));
            Route::Embeddings
        }
        (TestKind::TtsRtf | TestKind::TtsTtfaMs, _) => {
            members.insert(
                "input".to_owned(),
                Value::from(first.ok_or(Absent::NoInput)?),
            );
            Route::AudioSpeech
        }
        (TestKind::ImgS | TestKind::VidS, _) => {
            members.insert(
                "prompt".to_owned(),
                Value::from(first.ok_or(Absent::NoInput)?),
            );
            if let Some(size) = &inputs.size {
                members.insert("size".to_owned(), Value::from(size.as_str()));
            }
            if kind == TestKind::ImgS {
                Route::ImagesGenerations
            } else {
                Route::Videos
            }
        }
        (TestKind::AsrRtf, _) => {
            let clip = inputs.clip.ok_or(Absent::NoInput)?;
            return Ok(form(model, &clip, &inputs.request));
        }
        _ => return Err(Absent::TestNotBuilt),
    };
    // The release's members, after Fire's: one that names a member Fire writes is not applied,
    // so what is measured is the run's model on the profile's input (D-F06-83).
    for (name, value) in &inputs.request {
        members.entry(name.clone()).or_insert_with(|| value.clone());
    }
    Ok(Built {
        route,
        // A map of strings and the release's own values always serialises.
        body: serde_json::to_vec(&Value::Object(members)).unwrap_or_default(),
        content_type: "application/json".to_owned(),
    })
}

/// A transcription's form: `model`, `file` the clip, then each of the release's members as a
/// field — a string as it is, any other value as its JSON text.
fn form(model: &str, clip: &Clip<'_>, request: &BTreeMap<String, Value>) -> Built {
    let mut fields: Vec<(String, String)> = vec![("model".to_owned(), model.to_owned())];
    for (name, value) in request {
        if name == "model" || name == "file" {
            continue;
        }
        let text = match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        fields.push((name.clone(), text));
    }
    // A boundary that no part holds.
    let holds = |boundary: &str| {
        clip.bytes
            .windows(boundary.len())
            .any(|window| window == boundary.as_bytes())
            || fields
                .iter()
                .any(|(name, text)| name.contains(boundary) || text.contains(boundary))
            || clip.name.contains(boundary)
    };
    // A part of the form is finite, so a number past its length is never in it.
    let boundary = (0..=fields.len() + clip.bytes.len())
        .map(|n| format!("{BOUNDARY}-{n}"))
        .find(|boundary| !holds(boundary))
        .unwrap_or_else(|| BOUNDARY.to_owned());
    let mut body = Vec::with_capacity(clip.bytes.len() + 512);
    for (name, text) in &fields {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{text}\r\n"
            )
            .as_bytes(),
        );
    }
    let file = clip.name.replace(['"', '\r', '\n'], "_");
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(clip.bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Built {
        route: Route::AudioTranscriptions,
        body,
        content_type: format!("multipart/form-data; boundary={boundary}"),
    }
}

/// How many of a speech answer's first bytes are kept: enough for its header, whatever chunks
/// stand before the samples.
const AUDIO_HEAD: usize = 4096;
/// How many bytes of a job's document are kept to read it.
const DOCUMENT: usize = 64 * 1024;

/// One test of a slot other than text, run as the profile says.
pub(crate) fn one(
    through: &Through<'_>,
    profile: &BenchProfile,
    test: BenchTest,
    inputs: &Inputs<'_>,
    timings: &dyn Fn() -> Vec<RequestTiming>,
    limits: &Limits,
) -> TestRecord {
    let clip_ms = (test.test == TestKind::AsrRtf)
        .then_some(inputs.clip)
        .flatten()
        .and_then(|clip| clip.seconds)
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .map(|seconds| {
            // A recording's length in milliseconds: far inside what a whole number holds.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let ms = (seconds * 1000.0).round() as u64;
            ms
        });
    let built = match build(profile.slot, test.test, through.model, inputs) {
        Ok(built) => built,
        Err(absent) => {
            return TestRecord {
                test: test.test,
                asked_tokens: None,
                sent_is_estimate: false,
                samples: Vec::new(),
                clip_ms,
                absent: Some(absent),
            };
        }
    };
    let send = || {
        if built.route == Route::Videos {
            job(through, &built, limits)
        } else {
            let keep = if built.route == Route::AudioSpeech {
                AUDIO_HEAD
            } else {
                0
            };
            exchange(
                through,
                &Asking {
                    method: LoopbackMethod::Post,
                    path: path_of(built.route),
                    content_type: Some(&built.content_type),
                    accept: None,
                    body: &built.body,
                    keep,
                },
                limits,
            )
        }
    };
    for _ in 0..profile.warmup {
        let _ = send();
    }
    let mut samples = Vec::new();
    for _ in 0..profile.repetitions {
        let seen = send();
        let measured = sample(&seen, built.route, timings);
        let cut = measured.cut == Some(true);
        samples.push(measured);
        if cut {
            break;
        }
    }
    let absent = absent(test.test, &samples, clip_ms);
    TestRecord {
        test: test.test,
        asked_tokens: None,
        sent_is_estimate: false,
        samples,
        clip_ms,
        absent,
    }
}

/// The path a route is asked at: the first of its table, the one that names the model.
fn path_of(route: Route) -> &'static str {
    route.paths()[0].path
}

/// A duration in microseconds.
fn micros(time: Duration) -> u64 {
    u64::try_from(time.as_micros()).unwrap_or(u64::MAX)
}

/// A duration in milliseconds.
fn millis(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

/// One repetition: what the client saw, with the endpoint's newest timing of a request of the
/// same route and status beside it.
fn sample(seen: &Seen, route: Route, timings: &dyn Fn() -> Vec<RequestTiming>) -> RequestSample {
    if seen.cut {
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
    let timing = seen.status.and_then(|status| {
        timings()
            .into_iter()
            .rev()
            .find(|timing| timing.route == Some(route) && timing.job.is_none())
            .filter(|timing| timing.status == status)
    });
    RequestSample {
        cut: None,
        status: seen.status,
        first_byte_ms: seen.first_byte.map(millis),
        stream_ms: seen.stream.map(millis),
        answer_us: seen.answer.map(micros),
        audio_us: (route == Route::AudioSpeech)
            .then(|| wav_length(&seen.kept, seen.bytes))
            .flatten(),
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

/// Why a test of another slot has no figure, when it has none (D-F06-85).
fn absent(test: TestKind, samples: &[RequestSample], clip_ms: Option<u64>) -> Option<Absent> {
    if samples.iter().any(|sample| sample.cut == Some(true)) {
        return Some(Absent::Cut);
    }
    let answered = |sample: &RequestSample| {
        sample.status == Some(200) && sample.answer_us.is_some() && sample.first_byte_ms.is_some()
    };
    if samples.is_empty() || !samples.iter().all(answered) {
        return Some(Absent::RequestFailed);
    }
    match test {
        TestKind::EmbTps if samples.iter().any(|sample| sample.prompt_tokens.is_none()) => {
            Some(Absent::NoUsage)
        }
        TestKind::AsrRtf if clip_ms.is_none_or(|ms| ms == 0) => Some(Absent::NoDuration),
        TestKind::TtsRtf
            if samples
                .iter()
                .any(|sample| sample.audio_us.is_none_or(|us| us == 0)) =>
        {
            Some(Absent::NoDuration)
        }
        _ => None,
    }
}

/// The length of the audio a WAV answer holds, in microseconds: its sample frames over its rate,
/// the format's own arithmetic. `head` is the answer's first bytes and `bytes` its whole length,
/// which counts where the header states the data's length as unknown (a stream). `None`: it is
/// not WAV, or states no rate or no frame.
pub(crate) fn wav_length(head: &[u8], bytes: u64) -> Option<u64> {
    if head.len() < 12 || &head[..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return None;
    }
    let word = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(head.get(at..at + 4)?.try_into().ok()?))
    };
    let half = |at: usize| -> Option<u16> {
        Some(u16::from_le_bytes(head.get(at..at + 2)?.try_into().ok()?))
    };
    let mut at = 12;
    let mut format: Option<(u32, u16)> = None;
    while at + 8 <= head.len() {
        let id = &head[at..at + 4];
        let size = word(at + 4)?;
        let body = at + 8;
        if id == b"fmt " {
            // The rate, and the bytes of one frame of every channel.
            format = Some((word(body + 4)?, half(body + 12)?));
        } else if id == b"data" {
            let (rate, frame) = format?;
            if rate == 0 || frame == 0 {
                return None;
            }
            let left = bytes.saturating_sub(body as u64);
            let data = if size == u32::MAX || u64::from(size) > left {
                left
            } else {
                u64::from(size)
            };
            let frames = data / u64::from(frame);
            if frames == 0 {
                return None;
            }
            return Some(frames.saturating_mul(1_000_000) / u64::from(rate));
        }
        // A chunk of an odd size is followed by a pad byte.
        let size = usize::try_from(size).ok()?;
        at = body.checked_add(size)?.checked_add(size & 1)?;
    }
    None
}

/// A video, as a job through the endpoint (D-F06-86): submitted, read until it ends, and
/// deleted. The answer's time is from the submit written to the first reading that says it is
/// `done`; a job that fails or is cancelled is a request with no whole answer.
fn job(through: &Through<'_>, built: &Built, limits: &Limits) -> Seen {
    let began = Instant::now();
    let submitted = exchange(
        through,
        &Asking {
            method: LoopbackMethod::Post,
            path: path_of(Route::Videos),
            content_type: Some(&built.content_type),
            accept: None,
            body: &built.body,
            keep: DOCUMENT,
        },
        limits,
    );
    let id = serde_json::from_slice::<Value>(&submitted.kept)
        .ok()
        .and_then(|document| document.get("id")?.as_str().map(str::to_owned))
        // A job's id as the endpoint writes it: letters, digits, `_` and `-`.
        .filter(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        });
    let Some(id) = id.filter(|_| submitted.status == Some(200)) else {
        return Seen {
            kept: Vec::new(),
            answer: None,
            ..submitted
        };
    };
    let path = format!("{}/{id}", path_of(Route::Videos));
    let read = || {
        exchange(
            through,
            &Asking {
                method: LoopbackMethod::Get,
                path: &path,
                content_type: None,
                accept: None,
                body: &[],
                keep: DOCUMENT,
            },
            limits,
        )
    };
    let until = began + limits.total_job;
    let mut seen = Seen {
        kept: Vec::new(),
        answer: None,
        ..submitted
    };
    loop {
        let so_far = began.elapsed();
        // A twentieth of the time so far, within bounds: the figure is at most that late.
        let pause = (so_far / 20).clamp(Duration::from_millis(50), Duration::from_secs(5));
        if Instant::now() + pause >= until {
            seen.cut = true;
            break;
        }
        std::thread::sleep(pause);
        let looked = read();
        let status = serde_json::from_slice::<Value>(&looked.kept)
            .ok()
            .and_then(|document| document.get("status")?.as_str().map(str::to_owned));
        match (looked.status, status.as_deref()) {
            (Some(200), Some("done")) => {
                seen.answer = Some(began.elapsed());
                break;
            }
            (Some(200), Some("queued" | "running")) => {}
            // It failed or was cancelled: there is no whole answer to time.
            (Some(200), _) => break,
            // It could not be read: the reading's own answer is the sample's.
            (status, _) => {
                seen.status = status;
                break;
            }
        }
    }
    // Every job the test made is deleted once read: no output of a benchmark stays on disk.
    let _ = exchange(
        through,
        &Asking {
            method: LoopbackMethod::Delete,
            path: &path,
            content_type: None,
            accept: None,
            body: &[],
            keep: 0,
        },
        limits,
    );
    seen
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;
    use crate::prompt::Estimator;

    const PROMPT: &str = "The first paragraph.\n\nThe second one.\n\n\n\nA third.\n";

    fn inputs(request: Value) -> Inputs<'static> {
        Inputs {
            sizing: Sizing {
                prompt: PROMPT,
                estimator: Estimator::named("chars-div-4"),
            },
            clip: Some(Clip {
                name: "speech.wav",
                bytes: b"RIFF0000WAVE",
                seconds: Some(11.0),
            }),
            request: serde_json::from_value(request).unwrap(),
            size: Some("512x512".to_owned()),
        }
    }

    fn json_of(built: &Built) -> Value {
        serde_json::from_slice(&built.body).unwrap()
    }

    #[test]
    fn each_kind_is_asked_on_its_route_with_the_public_members_then_the_releases() {
        let given = inputs(json!({ "n": 1, "model": "not-this", "response_format": "wav" }));
        let embedded = build(Slot::Embeddings, TestKind::EmbTps, "m", &given).unwrap();
        assert_eq!(embedded.route, Route::Embeddings);
        assert_eq!(
            json_of(&embedded),
            json!({ "model": "m", "input": ["The first paragraph.", "The second one.", "A third."],
                    "n": 1, "response_format": "wav" })
        );
        let ranked = build(Slot::Rerank, TestKind::EmbTps, "m", &given).unwrap();
        assert_eq!(ranked.route, Route::Rerank);
        assert_eq!(json_of(&ranked)["query"], json!("The first paragraph."));
        assert_eq!(
            json_of(&ranked)["documents"],
            json!(["The second one.", "A third."])
        );
        let spoken = build(Slot::Tts, TestKind::TtsRtf, "m", &given).unwrap();
        assert_eq!(spoken.route, Route::AudioSpeech);
        assert_eq!(json_of(&spoken)["input"], json!("The first paragraph."));
        assert_eq!(json_of(&spoken)["response_format"], json!("wav"));
        // An image is asked at the size it was planned at; the release's members follow, and
        // one that names a member Fire writes is not applied.
        let drawn = build(Slot::Image, TestKind::ImgS, "m", &given).unwrap();
        assert_eq!(drawn.route, Route::ImagesGenerations);
        assert_eq!(
            json_of(&drawn),
            json!({ "model": "m", "prompt": "The first paragraph.", "size": "512x512", "n": 1,
                    "response_format": "wav" })
        );
        assert_eq!(
            build(Slot::Video, TestKind::VidS, "m", &given)
                .unwrap()
                .route,
            Route::Videos
        );
        // A transcription is a form: the model, the release's fields, the clip as its file.
        let heard = build(
            Slot::Stt,
            TestKind::AsrRtf,
            "m",
            &inputs(json!({ "response_format": "json", "temperature": 0 })),
        )
        .unwrap();
        assert_eq!(heard.route, Route::AudioTranscriptions);
        assert!(
            heard
                .content_type
                .starts_with("multipart/form-data; boundary=")
        );
        let text = String::from_utf8_lossy(&heard.body);
        assert!(text.contains("name=\"model\"\r\n\r\nm\r\n"), "{text}");
        assert!(text.contains("name=\"response_format\"\r\n\r\njson\r\n"));
        assert!(text.contains("name=\"temperature\"\r\n\r\n0\r\n"));
        assert!(text.contains("name=\"file\"; filename=\"speech.wav\""));
        assert!(text.contains("RIFF0000WAVE"));
    }

    #[test]
    fn a_test_without_its_input_sends_nothing_and_says_so() {
        let mut given = inputs(json!({}));
        given.clip = None;
        assert_eq!(
            build(Slot::Stt, TestKind::AsrRtf, "m", &given),
            Err(Absent::NoInput)
        );
        let empty = Inputs {
            sizing: Sizing {
                prompt: "\n\n",
                estimator: None,
            },
            ..inputs(json!({}))
        };
        for (slot, kind) in [
            (Slot::Embeddings, TestKind::EmbTps),
            (Slot::Tts, TestKind::TtsRtf),
            (Slot::Image, TestKind::ImgS),
        ] {
            assert_eq!(build(slot, kind, "m", &empty), Err(Absent::NoInput));
        }
        // A rerank needs a query and at least one document.
        let one = Inputs {
            sizing: Sizing {
                prompt: "Only one.",
                estimator: None,
            },
            ..inputs(json!({}))
        };
        assert_eq!(
            build(Slot::Rerank, TestKind::EmbTps, "m", &one),
            Err(Absent::NoInput)
        );
    }

    /// A WAV header of one channel, 16 bits, at `rate`, stating `data` bytes of samples.
    fn wav(rate: u32, data: u32, extra_chunk: bool) -> Vec<u8> {
        let mut wav = b"RIFF\0\0\0\0WAVE".to_vec();
        if extra_chunk {
            wav.extend_from_slice(b"LIST");
            wav.extend_from_slice(&3_u32.to_le_bytes());
            wav.extend_from_slice(b"abc\0");
        }
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 2).to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data.to_le_bytes());
        wav
    }

    #[test]
    fn a_wav_answer_is_as_long_as_its_frames_over_its_rate() {
        // One second at 16 kHz: 32,000 bytes of 16-bit samples.
        let head = wav(16_000, 32_000, false);
        let whole = head.len() as u64 + 32_000;
        assert_eq!(wav_length(&head, whole), Some(1_000_000));
        // A chunk before the format, of an odd size and its pad byte, is stepped over.
        let padded = wav(16_000, 32_000, true);
        assert_eq!(
            wav_length(&padded, padded.len() as u64 + 32_000),
            Some(1_000_000)
        );
        // A stream states its data's length as unknown: the bytes that came count.
        let streamed = wav(16_000, u32::MAX, false);
        assert_eq!(
            wav_length(&streamed, streamed.len() as u64 + 16_000),
            Some(500_000)
        );
        // Not WAV, no rate, no frame: no length.
        assert_eq!(wav_length(b"ID3\x04 not a wave", 100), None);
        assert_eq!(wav_length(&wav(0, 32_000, false), 40_000), None);
        assert_eq!(wav_length(&head, head.len() as u64), None);
    }
}
