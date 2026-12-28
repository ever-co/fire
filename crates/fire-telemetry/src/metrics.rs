// SPDX-License-Identifier: Apache-2.0
//! `GET /fire/v1/metrics` in the standard text format for scrapers (spec F18, D-F18-6).
//!
//! Written by hand: one exporter needs no metrics library. Every name is prefixed `fire_`;
//! labels are `device` (a stable device id), `model` (the served id), `service` and
//! `status_class`. Counters count from the server's start, as scrapers expect. **A gauge with no
//! figure is not written at all, never written as 0**, and a metric with no line has no header.

use std::fmt::Write as _;

use fire_types::telemetry::{ModelMinute, SPEED_BUCKETS_TPS, Sample, TIME_BUCKETS_MS};
use fire_types::{Channel, ServiceState};

use crate::buckets;
use crate::usage::Totals;

/// The build, for `fire_build_info`.
#[derive(Debug, Clone, Copy)]
pub struct Build<'a> {
    /// Fire's version.
    pub version: &'a str,
    /// Its channel.
    pub channel: Channel,
    /// The commit it was built from.
    pub commit: &'a str,
}

/// What the text is written from.
#[derive(Debug, Clone, Copy)]
pub struct MetricsInput<'a> {
    /// The newest sample. `None`: none was taken yet.
    pub sample: Option<&'a fire_types::telemetry::Sample>,
    /// What each model served since start.
    pub totals: &'a [(String, Totals)],
    /// Each model's last full minute, for the gauges read from it.
    pub last_minute: &'a [ModelMinute],
    /// How many models are loaded now. `None`: not known.
    pub models_loaded: Option<u64>,
    /// The build.
    pub build: Build<'a>,
    /// The knowledge-base release in use. `None`: none.
    pub kb: Option<(Channel, u64)>,
}

/// One metric: its header, then its lines.
struct Family {
    name: &'static str,
    kind: &'static str,
    help: &'static str,
    lines: Vec<String>,
}

impl Family {
    const fn new(name: &'static str, kind: &'static str, help: &'static str) -> Self {
        Self {
            name,
            kind,
            help,
            lines: Vec::new(),
        }
    }

    fn line(&mut self, suffix: &str, labels: &[(&str, &str)], value: f64) {
        let mut line = format!("{}{suffix}", self.name);
        if !labels.is_empty() {
            line.push('{');
            for (index, (name, label)) in labels.iter().enumerate() {
                if index > 0 {
                    line.push(',');
                }
                let _ = write!(line, "{name}=\"{}\"", escape(label));
            }
            line.push('}');
        }
        let _ = write!(line, " {}", number(value));
        self.lines.push(line);
    }

    fn write(&self, out: &mut String) {
        if self.lines.is_empty() {
            return;
        }
        let _ = writeln!(out, "# HELP {} {}", self.name, self.help);
        let _ = writeln!(out, "# TYPE {} {}", self.name, self.kind);
        for line in &self.lines {
            out.push_str(line);
            out.push('\n');
        }
    }
}

/// The text of `/fire/v1/metrics`.
#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
pub fn render(input: &MetricsInput<'_>) -> String {
    let mut families = Vec::new();

    let mut cpu = Family::new(
        "fire_cpu_busy_percent",
        "gauge",
        "The share of all logical processors' time that was not idle, per cent.",
    );
    let mut available = Family::new(
        "fire_memory_available_bytes",
        "gauge",
        "Main memory the system calls available, in bytes.",
    );
    let mut total = Family::new(
        "fire_memory_total_bytes",
        "gauge",
        "Main memory installed, in bytes.",
    );
    let mut gpu = [
        Family::new(
            "fire_gpu_utilization_percent",
            "gauge",
            "How busy a graphics processor was, per cent.",
        ),
        Family::new(
            "fire_gpu_memory_used_bytes",
            "gauge",
            "A graphics processor's own memory in use, in bytes.",
        ),
        Family::new(
            "fire_gpu_memory_total_bytes",
            "gauge",
            "A graphics processor's own memory, in bytes.",
        ),
        Family::new(
            "fire_gpu_temperature_celsius",
            "gauge",
            "A graphics processor's temperature, in degrees Celsius.",
        ),
        Family::new(
            "fire_gpu_power_watts",
            "gauge",
            "What a graphics processor drew, in watts.",
        ),
    ];
    let mut up = Family::new(
        "fire_service_up",
        "gauge",
        "1 when an instance is ready, 0 otherwise.",
    );
    let mut resident = Family::new(
        "fire_service_resident_bytes",
        "gauge",
        "An instance's process resident memory, in bytes.",
    );
    if let Some(sample) = input.sample {
        system(sample, &mut cpu, &mut available, &mut total);
        for device in sample.devices.iter().filter(|device| !device.id_not_stable) {
            let labels = [("device", device.id.as_str())];
            let figures = [
                device.utilization_percent,
                device.memory_used_bytes.map(|bytes| bytes as f64),
                device.memory_total_bytes.map(|bytes| bytes as f64),
                device.temperature_celsius,
                device.power_watts,
            ];
            for (family, figure) in gpu.iter_mut().zip(figures) {
                if let Some(figure) = figure {
                    family.line("", &labels, figure);
                }
            }
        }
        for service in &sample.services {
            let id = service.id.to_string();
            let model = service.model.clone().unwrap_or_default();
            let labels = [("service", id.as_str()), ("model", model.as_str())];
            up.line(
                "",
                &labels,
                if service.state == ServiceState::Ready {
                    1.0
                } else {
                    0.0
                },
            );
            if let Some(bytes) = service.resident_bytes {
                resident.line("", &labels, bytes as f64);
            }
        }
    }
    families.extend([cpu, available, total]);
    families.extend(gpu);
    families.extend([up, resident]);

    let mut requests = Family::new(
        "fire_inference_requests_total",
        "counter",
        "Requests to the model endpoint since the server started, by the class of the answer.",
    );
    let mut prompt = Family::new(
        "fire_inference_prompt_tokens_total",
        "counter",
        "Prompt tokens the engines stated since the server started.",
    );
    let mut completion = Family::new(
        "fire_inference_completion_tokens_total",
        "counter",
        "Completion tokens the engines stated since the server started.",
    );
    let mut first_byte = Family::new(
        "fire_inference_first_byte_seconds",
        "histogram",
        "From sending a request to the engine to its first byte, in seconds.",
    );
    let mut queue = Family::new(
        "fire_inference_queue_seconds",
        "histogram",
        "How long a request waited before it reached the engine, in seconds.",
    );
    for (model, totals) in input.totals {
        let model = model.as_str();
        for (class, count) in [
            ("2xx", totals.requests.ok),
            ("4xx", totals.requests.client),
            ("5xx", totals.requests.server),
            ("upstream", totals.requests.upstream),
        ] {
            requests.line(
                "",
                &[("model", model), ("status_class", class)],
                count as f64,
            );
        }
        if let Some(tokens) = totals.prompt_tokens {
            prompt.line("", &[("model", model)], tokens as f64);
        }
        if let Some(tokens) = totals.completion_tokens {
            completion.line("", &[("model", model)], tokens as f64);
        }
        histogram(
            &mut first_byte,
            model,
            &totals.first_byte_ms,
            totals.first_byte_sum_ms,
        );
        histogram(&mut queue, model, &totals.queued_ms, totals.queued_sum_ms);
    }
    let mut in_flight = Family::new(
        "fire_inference_in_flight",
        "gauge",
        "The most requests one model's instance served at once in the last full minute.",
    );
    let mut speed = Family::new(
        "fire_inference_generation_tokens_per_second",
        "gauge",
        "The median generation speed of the last full minute, read from buckets.",
    );
    for minute in input.last_minute {
        let labels = [("model", minute.model.as_str())];
        if let Some(most) = minute.in_flight_max {
            in_flight.line("", &labels, f64::from(most));
        }
        if let Some(median) = buckets::quantile(&SPEED_BUCKETS_TPS, &minute.generation_tps, 0.5) {
            speed.line("", &labels, median);
        }
    }
    let mut loaded = Family::new("fire_models_loaded", "gauge", "Models loaded now.");
    if let Some(count) = input.models_loaded {
        loaded.line("", &[], count as f64);
    }
    let mut build = Family::new(
        "fire_build_info",
        "gauge",
        "Always 1: the build's version, channel and commit as labels.",
    );
    build.line(
        "",
        &[
            ("version", input.build.version),
            ("channel", input.build.channel.as_str()),
            ("commit", input.build.commit),
        ],
        1.0,
    );
    let mut kb = Family::new(
        "fire_kb_release",
        "gauge",
        "The knowledge-base release in use, by its channel.",
    );
    if let Some((channel, release)) = input.kb {
        kb.line("", &[("channel", channel.as_str())], release as f64);
    }
    families.extend([
        requests, prompt, completion, first_byte, queue, in_flight, speed, loaded, build, kb,
    ]);

    let mut out = String::new();
    for family in &families {
        family.write(&mut out);
    }
    out
}

#[allow(clippy::cast_precision_loss)]
fn system(sample: &Sample, cpu: &mut Family, available: &mut Family, total: &mut Family) {
    if let Some(busy) = sample.cpu.and_then(|cpu| cpu.busy_percent) {
        cpu.line("", &[], busy);
    }
    if let Some(memory) = sample.memory {
        if let Some(bytes) = memory.available_bytes {
            available.line("", &[], bytes as f64);
        }
        if let Some(bytes) = memory.total_bytes {
            total.line("", &[], bytes as f64);
        }
    }
}

/// A histogram's lines from buckets of [`TIME_BUCKETS_MS`]: cumulative, in seconds.
#[allow(clippy::cast_precision_loss)]
fn histogram(
    family: &mut Family,
    model: &str,
    counts: &fire_types::telemetry::Buckets,
    sum_ms: u64,
) {
    let all = buckets::total(counts);
    if all == 0 {
        return;
    }
    let mut seen = 0;
    for (bound, counted) in TIME_BUCKETS_MS.iter().zip(&counts.0) {
        seen += counted;
        let le = number(*bound as f64 / 1000.0);
        family.line(
            "_bucket",
            &[("model", model), ("le", le.as_str())],
            seen as f64,
        );
    }
    family.line("_bucket", &[("model", model), ("le", "+Inf")], all as f64);
    family.line("_sum", &[("model", model)], sum_ms as f64 / 1000.0);
    family.line("_count", &[("model", model)], all as f64);
}

/// A number as the format writes it: whole numbers without a fraction.
#[allow(clippy::cast_possible_truncation, clippy::float_cmp)]
fn number(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// A label's value with `\`, `"` and line ends escaped.
fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use fire_types::telemetry::{CpuReading, MemoryReading};

    use super::*;
    use crate::UsageSink;

    /// Checks one line of the text format: a name, optional labels, a number.
    fn parses(line: &str) -> bool {
        if line.starts_with("# HELP ") || line.starts_with("# TYPE ") {
            return true;
        }
        let Some((head, value)) = line.rsplit_once(' ') else {
            return false;
        };
        let name_end = head.find('{').unwrap_or(head.len());
        let name = &head[..name_end];
        let named = name.chars().enumerate().all(|(index, c)| {
            c == '_' || c == ':' || c.is_ascii_alphabetic() || (index > 0 && c.is_ascii_digit())
        });
        let labels_ok =
            name_end == head.len() || (head.ends_with('}') && head[name_end..].contains("=\""));
        named && labels_ok && (value.parse::<f64>().is_ok() || value == "+Inf")
    }

    #[test]
    fn a5_the_text_parses_writes_no_line_for_an_absent_figure_and_counts_since_start() {
        let sink = UsageSink::new();
        let mut minutes_requests = 0;
        for (at, status) in [
            ("2026-11-16T10:00:01.000Z", 200),
            ("2026-11-16T10:00:02.000Z", 200),
            ("2026-11-16T10:01:02.000Z", 503),
        ] {
            sink.record(&crate::usage::tests::timing(at, Some("qwen"), status));
        }
        let minutes = sink.drain_before("2026-11-16T10:02:00.000Z".parse().unwrap());
        for (_, models) in &minutes {
            minutes_requests += crate::usage::requests(&models[0].requests);
        }
        let sample = Sample {
            at: "2026-11-16T10:02:00.000Z".parse().unwrap(),
            interval_ms: 10_000,
            cpu: Some(CpuReading {
                busy_percent: Some(12.5),
            }),
            // The system gave the total and not what is available.
            memory: Some(MemoryReading {
                total_bytes: Some(1024),
                available_bytes: None,
            }),
            devices: Vec::new(),
            services: Vec::new(),
            storage: None,
            replayed: false,
        };
        let totals = sink.totals();
        let text = render(&MetricsInput {
            sample: Some(&sample),
            totals: &totals,
            last_minute: &minutes.last().unwrap().1,
            models_loaded: None,
            build: Build {
                version: "0.1.0",
                channel: Channel::Edge,
                commit: "abc",
            },
            kb: Some((Channel::Edge, 43)),
        });
        for line in text.lines() {
            assert!(parses(line), "{line}");
        }
        assert!(text.contains("fire_cpu_busy_percent 12.5\n"));
        assert!(text.contains("fire_memory_total_bytes 1024\n"));
        assert!(
            !text.contains("fire_memory_available_bytes"),
            "absent, not 0"
        );
        assert!(
            !text.contains("fire_gpu_"),
            "no device, no line and no header"
        );
        assert!(!text.contains("fire_models_loaded"));
        // The counters equal the minutes' sums since start.
        let counted: f64 = text
            .lines()
            .filter(|line| line.starts_with("fire_inference_requests_total{"))
            .map(|line| line.rsplit_once(' ').unwrap().1.parse::<f64>().unwrap())
            .sum();
        #[allow(clippy::cast_precision_loss)]
        let expected = minutes_requests as f64;
        assert!((counted - expected).abs() < f64::EPSILON);
        assert!(text.contains(
            "fire_inference_requests_total{model=\"qwen\",status_class=\"upstream\"} 1\n"
        ));
        assert!(
            text.contains(
                "fire_inference_first_byte_seconds_bucket{model=\"qwen\",le=\"+Inf\"} 3\n"
            )
        );
        assert!(text.contains("fire_inference_first_byte_seconds_count{model=\"qwen\"} 3\n"));
        assert!(text.contains("fire_kb_release{channel=\"edge\"} 43\n"));
        assert!(
            text.contains("fire_build_info{version=\"0.1.0\",channel=\"edge\",commit=\"abc\"} 1\n")
        );
    }
}
