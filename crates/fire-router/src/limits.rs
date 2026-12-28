// SPDX-License-Identifier: Apache-2.0
//! The bounds of the mechanism (spec F11, D-F11-27).

use std::time::Duration;

/// One value that bounds what the endpoint reads, how long it waits and how much it keeps.
/// `fire serve` has no flag for any of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// The most of a request's body that is read, in bytes.
    pub max_body_bytes: u64,
    /// How long a request's body may take to arrive.
    pub body_deadline: Duration,
    /// Connections of this plane served at once, inside the server's own total.
    pub max_inference_connections: u32,
    /// How many requests may wait for a sequence of one instance.
    pub queue_len: u32,
    /// How long one of them may wait.
    pub queue_wait: Duration,
    /// How long the connection to an engine may take to open. The engine is ready, so this
    /// is short.
    pub upstream_connect: Duration,
    /// How long an engine may take to send the first byte of its answer. Long on purpose: on
    /// a processor alone, reading a long prompt takes minutes.
    pub upstream_first_byte: Duration,
    /// How long an engine may be silent in the middle of an answer.
    pub upstream_idle: Duration,
    /// How often the client is looked at while its request waits, runs or streams.
    pub client_poll: Duration,
    /// What a `Retry-After` says.
    pub retry_after: Duration,
    /// How deep the nesting of a request's body may be when its copy is read.
    pub json_depth: usize,
    /// How many timings are kept in memory; the oldest is dropped.
    pub timing_ring: usize,
    // ── M6 (spec F11, D-F11-59) ──
    /// The most of a form's body that is read, in bytes.
    pub max_upload_bytes: u64,
    /// The most parts a form has.
    pub max_multipart_parts: usize,
    /// The most bytes of one part's headers.
    pub max_part_header_bytes: usize,
    /// The most bytes of a named field of a form.
    pub max_field_bytes: usize,
    /// The longest recording a media helper converts, in seconds.
    pub max_audio_seconds: u64,
    /// The most pixels of an image a media helper converts.
    pub max_image_pixels: u64,
    /// How long a conversion may take.
    pub convert_deadline: Duration,
    /// The first pause between two looks at a job's status; it doubles to `job_poll_max`.
    pub job_poll: Duration,
    /// The longest pause between two looks at a job's status.
    pub job_poll_max: Duration,
    /// From a job's submit to the engine's `done`.
    pub job_deadline: Duration,
    /// The most bytes of a job's output that are kept.
    pub max_job_output_bytes: u64,
    /// How long an ended job is kept.
    pub job_ttl: Duration,
    /// The most jobs kept.
    pub max_jobs: usize,
    /// How long a realtime session may pass with no frame either way.
    pub ws_idle: Duration,
    /// How long a realtime session may last.
    pub ws_max_session: Duration,
    /// The most bytes a frame of a realtime session may state.
    pub max_frame_bytes: u64,
    /// How long a request waits for its on-demand model's load (D-F11-54, D-F11-59). Long on
    /// purpose, as `upstream_first_byte` is: on a processor a large model takes minutes.
    pub cold_wait: Duration,
}

impl Limits {
    /// The bounds a form is read inside.
    pub(crate) const fn form_bounds(&self) -> crate::form::FormBounds {
        crate::form::FormBounds {
            parts: self.max_multipart_parts,
            part_header_bytes: self.max_part_header_bytes,
            field_bytes: self.max_field_bytes,
        }
    }

    /// The bounds a media helper keeps.
    pub(crate) const fn media_bounds(&self) -> crate::media::MediaBounds {
        crate::media::MediaBounds {
            audio_seconds: self.max_audio_seconds,
            image_pixels: self.max_image_pixels,
            deadline: self.convert_deadline,
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_body_bytes: 8 << 20,
            body_deadline: Duration::from_secs(30),
            max_inference_connections: 16,
            queue_len: 16,
            queue_wait: Duration::from_secs(60),
            upstream_connect: Duration::from_secs(2),
            upstream_first_byte: Duration::from_secs(600),
            upstream_idle: Duration::from_secs(120),
            client_poll: Duration::from_millis(250),
            retry_after: Duration::from_secs(5),
            json_depth: 64,
            timing_ring: 256,
            max_upload_bytes: 64 << 20,
            max_multipart_parts: 32,
            max_part_header_bytes: 8 << 10,
            max_field_bytes: 64 << 10,
            max_audio_seconds: 1_800,
            max_image_pixels: 8_192 * 8_192,
            convert_deadline: Duration::from_secs(60),
            job_poll: Duration::from_secs(1),
            job_poll_max: Duration::from_secs(5),
            job_deadline: Duration::from_secs(3_600),
            max_job_output_bytes: 2 << 30,
            job_ttl: Duration::from_hours(24),
            max_jobs: 64,
            ws_idle: Duration::from_mins(5),
            ws_max_session: Duration::from_hours(1),
            max_frame_bytes: 16 << 20,
            cold_wait: Duration::from_secs(600),
        }
    }
}
