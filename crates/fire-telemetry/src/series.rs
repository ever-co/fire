// SPDX-License-Identifier: Apache-2.0
//! The dashboard's readings of the day files (spec F18, D-F18-7, D-F18-23): one series per
//! request, and the usage per UTC day and model.
//!
//! A series is read from the samples when the whole range lies inside their window and spans at
//! most two hours, from the minutes otherwise, and holds at most [`MAX_POINTS`] points: past
//! that, consecutive points are put together at a wider step. **A moment with no figure is left
//! out, never set to 0.**

use fire_state::StateError;
use fire_types::telemetry::{
    Minute, ModelMinute, SPEED_BUCKETS_TPS, Sample, SeriesDocument, SeriesMetric, SeriesSource,
    TIME_BUCKETS_MS, UsageDay, UsageDocument,
};
use fire_types::{TelemetrySettings, Timestamp};

use crate::buckets;
use crate::day;
use crate::store::TelemetryStore;
use crate::usage;

/// The most points one series holds.
pub const MAX_POINTS: usize = 2000;

/// The longest range read from the samples, in milliseconds: two hours.
pub const SAMPLES_SPAN_MS: i128 = 2 * day::HOUR_MS;

/// What a series is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesQuery {
    /// The figure.
    pub metric: SeriesMetric,
    /// The device or the model, for a metric keyed by one.
    pub key: Option<String>,
    /// The range's first instant.
    pub from: Timestamp,
    /// Its last.
    pub to: Timestamp,
}

/// The series `query` asks for, at `now`.
pub fn series(
    store: &TelemetryStore<'_>,
    settings: &TelemetrySettings,
    now: Timestamp,
    query: &SeriesQuery,
) -> Result<SeriesDocument, StateError> {
    let window_from = now.unix_millis() - i128::from(settings.samples_hours) * day::HOUR_MS;
    let span = query.to.unix_millis() - query.from.unix_millis();
    let usage_metric = query.metric.by_model();
    let from_samples = !usage_metric
        && settings.samples_hours > 0
        && query.from.unix_millis() >= window_from
        && span <= SAMPLES_SPAN_MS;
    let key = query.key.as_deref();
    let (source, base_step_s, points) = if from_samples {
        let samples = store.samples(query.from, query.to)?;
        let points = samples
            .iter()
            .filter_map(|sample| Some((sample.at, of_sample(sample, query.metric, key)?)))
            .collect();
        (
            SeriesSource::Samples,
            u64::from(settings.sample_seconds.max(1)),
            points,
        )
    } else {
        let minutes = store.minutes(query.from, query.to)?;
        let points = minutes
            .iter()
            .filter_map(|minute| Some((minute.at, of_minute(minute, query.metric, key)?)))
            .collect();
        let source = if matches!(
            query.metric,
            SeriesMetric::UsageFirstByteMsP50 | SeriesMetric::UsageGenerationTpsP50
        ) {
            SeriesSource::MinuteBuckets
        } else {
            SeriesSource::Minutes
        };
        (source, 60, points)
    };
    let (step_s, points) = reduce(query, base_step_s, points);
    Ok(SeriesDocument {
        metric: query.metric,
        key: query.key.clone(),
        step_s,
        source,
        points,
    })
}

/// Puts consecutive points together until there are at most [`MAX_POINTS`]: a count is summed,
/// any other figure averaged, each group at its window's first instant.
#[allow(clippy::cast_precision_loss)]
fn reduce(
    query: &SeriesQuery,
    base_step_s: u64,
    points: Vec<(Timestamp, f64)>,
) -> (u64, Vec<(Timestamp, f64)>) {
    let span_s =
        u64::try_from((query.to.unix_millis() - query.from.unix_millis()) / 1000).unwrap_or(0) + 1;
    // Grouped by windows of the step, a range has at most one point per window: the step
    // doubles until the windows are few enough.
    let mut step_s = base_step_s.max(1);
    while span_s.div_ceil(step_s) > MAX_POINTS as u64 {
        step_s = step_s.saturating_mul(2);
    }
    if step_s == base_step_s && points.len() <= MAX_POINTS {
        return (step_s, points);
    }
    let counts = matches!(
        query.metric,
        SeriesMetric::UsageRequests | SeriesMetric::UsageCompletionTokens
    );
    let window = i128::from(step_s) * 1000;
    let start = query.from.unix_millis();
    let mut out: Vec<(Timestamp, f64, u32)> = Vec::new();
    for (at, value) in points {
        let group = (at.unix_millis() - start).div_euclid(window);
        let Some(moment) = day::moment(start + group * window) else {
            continue;
        };
        match out.last_mut() {
            Some((last, sum, count)) if *last == moment => {
                *sum += value;
                *count += 1;
            }
            _ => out.push((moment, value, 1)),
        }
    }
    let points = out
        .into_iter()
        .map(|(at, sum, count)| (at, if counts { sum } else { sum / f64::from(count) }))
        .collect();
    (step_s, points)
}

#[allow(clippy::cast_precision_loss)]
fn of_sample(sample: &Sample, metric: SeriesMetric, key: Option<&str>) -> Option<f64> {
    let device = || {
        sample
            .devices
            .iter()
            .find(|device| !device.id_not_stable && Some(device.id.as_str()) == key)
    };
    match metric {
        SeriesMetric::CpuBusyPercent => sample.cpu?.busy_percent,
        SeriesMetric::MemoryAvailableBytes => sample.memory?.available_bytes.map(|v| v as f64),
        SeriesMetric::MemoryTotalBytes => sample.memory?.total_bytes.map(|v| v as f64),
        SeriesMetric::DeviceUtilizationPercent => device()?.utilization_percent,
        SeriesMetric::DeviceMemoryUsedBytes => device()?.memory_used_bytes.map(|v| v as f64),
        SeriesMetric::DeviceMemoryTotalBytes => device()?.memory_total_bytes.map(|v| v as f64),
        SeriesMetric::DeviceTemperatureCelsius => device()?.temperature_celsius,
        SeriesMetric::DevicePowerWatts => device()?.power_watts,
        SeriesMetric::StorageModelsFreeBytes => sample.storage?.models_free_bytes.map(|v| v as f64),
        SeriesMetric::UsageRequests
        | SeriesMetric::UsageCompletionTokens
        | SeriesMetric::UsageFirstByteMsP50
        | SeriesMetric::UsageGenerationTpsP50 => None,
    }
}

#[allow(clippy::cast_precision_loss)]
fn of_minute(minute: &Minute, metric: SeriesMetric, key: Option<&str>) -> Option<f64> {
    let device = || {
        minute
            .devices
            .iter()
            .find(|device| Some(device.id.as_str()) == key)
    };
    let model = || {
        minute
            .usage
            .iter()
            .find(|usage| Some(usage.model.as_str()) == key)
    };
    match metric {
        SeriesMetric::CpuBusyPercent => minute.cpu?.busy_percent,
        SeriesMetric::MemoryAvailableBytes => minute.memory?.available_bytes.map(|v| v as f64),
        SeriesMetric::MemoryTotalBytes => minute.memory?.total_bytes.map(|v| v as f64),
        SeriesMetric::DeviceUtilizationPercent => device()?.utilization_percent,
        SeriesMetric::DeviceMemoryUsedBytes => device()?.memory_used_bytes.map(|v| v as f64),
        SeriesMetric::DeviceMemoryTotalBytes => device()?.memory_total_bytes.map(|v| v as f64),
        SeriesMetric::DeviceTemperatureCelsius => device()?.temperature_celsius,
        SeriesMetric::DevicePowerWatts => device()?.power_watts,
        SeriesMetric::StorageModelsFreeBytes => minute.storage?.models_free_bytes.map(|v| v as f64),
        // A minute with no request of the model has no point: nothing was asked.
        SeriesMetric::UsageRequests => Some(usage::requests(&model()?.requests) as f64),
        SeriesMetric::UsageCompletionTokens => model()?.completion_tokens.map(|v| v as f64),
        SeriesMetric::UsageFirstByteMsP50 => {
            buckets::quantile(&TIME_BUCKETS_MS, &model()?.first_byte_ms, 0.5)
        }
        SeriesMetric::UsageGenerationTpsP50 => {
            buckets::quantile(&SPEED_BUCKETS_TPS, &model()?.generation_tps, 0.5)
        }
    }
}

/// The usage document (D-F18-23): the minutes of each UTC day summed per model, in date order,
/// then the order of `order` (`active.json`'s), then the order the other models were first
/// seen in.
pub fn usage_document(minutes: &[Minute], kept_days: u32, order: &[String]) -> UsageDocument {
    let mut by_day: Vec<(String, Vec<ModelMinute>)> = Vec::new();
    for minute in minutes {
        let date = day::day_of(minute.at);
        if by_day.last().map(|(last, _)| last) != Some(&date) {
            by_day.push((date, Vec::new()));
        }
        let Some((_, models)) = by_day.last_mut() else {
            continue;
        };
        for counted in &minute.usage {
            match models.iter_mut().find(|model| model.model == counted.model) {
                Some(model) => usage::merge(model, counted),
                None => models.push(counted.clone()),
            }
        }
    }
    let rank = |model: &str| {
        order
            .iter()
            .position(|named| named == model)
            .unwrap_or(usize::MAX)
    };
    let mut days = Vec::new();
    for (date, mut models) in by_day {
        // A stable sort: the models `order` does not name keep the order they were first seen.
        models.sort_by_key(|model| rank(&model.model));
        for model in models {
            days.push(UsageDay {
                date: date.clone(),
                model: model.model.clone(),
                requests: usage::requests(&model.requests),
                errors: usage::errors(&model.requests),
                prompt_tokens: model.prompt_tokens,
                completion_tokens: model.completion_tokens,
                ttft_ms: buckets::quantiles(&TIME_BUCKETS_MS, &model.first_byte_ms, true),
                tg_tps: buckets::quantiles(&SPEED_BUCKETS_TPS, &model.generation_tps, false),
            });
        }
    }
    UsageDocument { days, kept_days }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use fire_state::{StateDir, StateLock};
    use fire_types::telemetry::CpuReading;

    use super::*;
    use crate::UsageSink;

    fn root() -> (tempfile::TempDir, StateDir, StateLock) {
        let temp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(temp.path());
        let lock = StateLock::acquire(temp.path(), "test", "0.0.0").unwrap();
        (temp, dir, lock)
    }

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    #[test]
    fn a6_a_short_recent_range_is_read_from_samples_a_longer_one_from_minutes() {
        let (_temp, dir, lock) = root();
        let mut store = TelemetryStore::new(&dir);
        let settings = TelemetrySettings::default();
        let start = at("2026-11-16T10:00:00.000Z");
        // Ten minutes of samples every 10 s; every third one could not read the processor.
        let mut samples = Vec::new();
        for tick in 0..60 {
            let sample = Sample {
                at: day::shifted(start, tick * 10_000).unwrap(),
                interval_ms: 10_000,
                cpu: (tick % 3 != 0).then_some(CpuReading {
                    busy_percent: Some(10.0),
                }),
                memory: None,
                devices: Vec::new(),
                services: Vec::new(),
                storage: None,
                replayed: false,
            };
            store.append_sample(&lock, &sample, &settings).unwrap();
            samples.push(sample);
        }
        for minute in 0..10 {
            let begin = day::shifted(start, minute * 60_000).unwrap();
            let of: Vec<&Sample> = samples
                .iter()
                .filter(|sample| day::minute_of(sample.at) == begin)
                .collect();
            store
                .append_minute(&lock, &crate::sample::summarise(begin, &of), &settings)
                .unwrap();
        }
        let now = at("2026-11-16T10:10:00.000Z");
        let short = series(
            &store,
            &settings,
            now,
            &SeriesQuery {
                metric: SeriesMetric::CpuBusyPercent,
                key: None,
                from: start,
                to: at("2026-11-16T10:09:59.000Z"),
            },
        )
        .unwrap();
        assert_eq!(short.source, SeriesSource::Samples);
        assert_eq!(short.step_s, 10);
        assert_eq!(
            short.points.len(),
            40,
            "a moment with no figure is left out"
        );
        assert!(short.points.iter().all(|(_, value)| *value > 0.0));

        let long = series(
            &store,
            &settings,
            now,
            &SeriesQuery {
                metric: SeriesMetric::CpuBusyPercent,
                key: None,
                from: at("2026-11-16T06:00:00.000Z"),
                to: now,
            },
        )
        .unwrap();
        assert_eq!(long.source, SeriesSource::Minutes);
        assert_eq!(long.step_s, 60);
        assert_eq!(long.points.len(), 10);
    }

    #[test]
    fn a6_a_series_holds_at_most_two_thousand_points() {
        let query = SeriesQuery {
            metric: SeriesMetric::UsageRequests,
            key: Some("qwen".to_owned()),
            from: at("2026-11-01T00:00:00.000Z"),
            to: at("2026-11-16T00:00:00.000Z"),
        };
        let points: Vec<_> = (0..21_600)
            .map(|minute| {
                (
                    day::shifted(query.from, i128::from(minute) * 60_000).unwrap(),
                    1.0,
                )
            })
            .collect();
        let (step, reduced) = reduce(&query, 60, points);
        assert!(reduced.len() <= MAX_POINTS);
        assert!(step > 60);
        // A count is summed, so nothing is lost by putting points together.
        assert!((reduced.iter().map(|(_, v)| v).sum::<f64>() - 21_600.0).abs() < f64::EPSILON);
    }

    #[test]
    fn a18_usage_sums_each_day_per_model_with_errors_from_three_classes() {
        let sink = UsageSink::new();
        let mut silent =
            crate::usage::tests::timing("2026-11-15T10:00:00.000Z", Some("embed"), 200);
        silent.prompt_tokens = None;
        silent.completion_tokens = None;
        sink.record(&silent);
        for (at, status) in [
            ("2026-11-15T10:00:00.000Z", 200),
            ("2026-11-15T11:00:00.000Z", 500),
            ("2026-11-16T09:00:00.000Z", 200),
        ] {
            sink.record(&crate::usage::tests::timing(at, Some("qwen"), status));
        }
        let mut refused =
            crate::usage::tests::timing("2026-11-15T12:00:00.000Z", Some("qwen"), 429);
        refused.source = fire_types::AnswerSource::Router;
        sink.record(&refused);
        let minutes: Vec<Minute> = sink
            .drain_before(at("2026-11-17T00:00:00.000Z"))
            .into_iter()
            .map(|(begin, usage)| Minute {
                usage,
                ..crate::sample::summarise(begin, &[])
            })
            .collect();
        let document = usage_document(&minutes, 30, &["qwen".to_owned(), "embed".to_owned()]);
        let rows: Vec<_> = document
            .days
            .iter()
            .map(|day| {
                (
                    day.date.as_str(),
                    day.model.as_str(),
                    day.requests,
                    day.errors,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("2026-11-15", "qwen", 3, 2),
                ("2026-11-15", "embed", 1, 0),
                ("2026-11-16", "qwen", 1, 0),
            ]
        );
        assert_eq!(document.days[1].prompt_tokens, None, "no engine stated one");
        assert_eq!(document.days[0].completion_tokens, Some(120));
        assert_eq!(document.days[0].ttft_ms.unwrap().p50, 100.0);
        assert!(document.days[0].ttft_ms.unwrap().p95.is_some());
        assert_eq!(document.kept_days, 30);
    }
}
