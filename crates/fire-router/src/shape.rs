// SPDX-License-Identifier: Apache-2.0
//! The public shapes, in one place (spec F11, D-F11-60): the paths of the route table and the
//! names of the members Fire reads or writes in the shapes clients speak. Nothing of an engine
//! is here — an engine's paths, members and conditions come from its adapter at run time — and
//! the discipline test allows these names and no others anywhere in the crate.

/// The path of the chat route on this endpoint.
pub const CHAT_PATH: &str = "/v1/chat/completions";
/// The path of the completions route on this endpoint.
pub const COMPLETIONS_PATH: &str = "/v1/completions";
/// The path of the list of models on this endpoint.
pub const MODELS_PATH: &str = "/v1/models";
/// The path of a job's output (D-F11-47).
pub(crate) const JOB_CONTENT_PATH: &str = "/v1/videos/{job_id}/content";

/// The member, or the form field, that names the model.
pub(crate) const MODEL: &str = "model";
/// The member, or the form field, that asks for the answer as a stream.
pub(crate) const STREAM: &str = "stream";
/// The member, or the form field, that names the format of the answer.
pub(crate) const RESPONSE_FORMAT: &str = "response_format";
/// The form fields that are read: the three above, and nothing of a file.
pub(crate) const FORM_FIELDS: [&str; 3] = [MODEL, STREAM, RESPONSE_FORMAT];
/// The value of `response_format` that asks for an image by address, which Fire does not serve
/// (D-F11-45).
pub(crate) const URL: &str = "url";

/// The form part a media helper converts when the adapter does not say: the public shape's
/// file (D-F11-46).
pub(crate) const FILE: &str = "file";
/// The form part an image is in on `images_edits`.
pub(crate) const IMAGE: &str = "image";

// ── what a fill writes and reads (D-F11-45) ──
/// A transcription's text, and a segment's.
pub(crate) const TEXT: &str = "text";
/// A transcription's timed segments.
pub(crate) const SEGMENTS: &str = "segments";
/// A segment's number in `verbose_json`.
pub(crate) const ID: &str = "id";
/// Where a segment begins, in seconds.
pub(crate) const START: &str = "start";
/// Where a segment ends, in seconds.
pub(crate) const END: &str = "end";
/// A transcription's language, where the engine stated one.
pub(crate) const LANGUAGE: &str = "language";
/// A recording's length, where the engine stated one.
pub(crate) const DURATION: &str = "duration";
/// When an answer of images was made.
pub(crate) const CREATED: &str = "created";
/// An answer's images.
pub(crate) const DATA: &str = "data";
/// An image as base 64.
pub(crate) const B64_JSON: &str = "b64_json";

// ── the media types of the answers a fill builds ──
/// JSON.
pub(crate) const JSON: &str = "application/json";
/// Plain text, and subtitles in the SRT form.
pub(crate) const TEXT_PLAIN: &str = "text/plain; charset=utf-8";
/// Subtitles in the SRT form.
pub(crate) const SRT: &str = "text/plain; charset=utf-8";
/// Subtitles in the VTT form.
pub(crate) const VTT: &str = "text/vtt; charset=utf-8";
