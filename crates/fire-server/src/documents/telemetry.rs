// SPDX-License-Identifier: Apache-2.0
//! Telemetry and sharing, as the control plane serves them (spec F18, D-F18-5 … D-F18-7,
//! D-F18-16, D-F18-23; spec F14's `AR-F12-F14-7`, `-10`, `-11`).
//!
//! Every document here is `fire-telemetry`'s, read from the state root and — for the figures of
//! this server's own run, the counters since start and the newest sample — from what the command
//! running the server mounts ([`Live`]). Nothing here writes: the switch and the send are
//! writing routes, carried by the `Host`.

use std::collections::BTreeMap;

use fire_kb::Kb;
use fire_state::{StateDir, StateError};
use fire_telemetry::share::document::{self, Context};
use fire_telemetry::share::{ReleaseFacts, receipts, send};
use fire_telemetry::store::TelemetryStore;
use fire_telemetry::{Totals, events, metrics, series};
use fire_types::bench::BenchRecord;
use fire_types::telemetry::{
    ModelMinute, Receipt, Sample, SeriesDocument, SeriesMetric, SharePreview, SharingStatus,
    UsageDocument,
};
use fire_types::{Config, TelemetrySettings, Timestamp};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{ApiError, Reason};
use crate::route::{Reader, Stored};
use crate::view::ReadView;

/// What the command running the server knows of its own run: the counters since start, the
/// newest sample, the last whole minute (D-F18-6).
pub trait Live: Send + Sync {
    /// The newest sample. `None`: none was taken yet.
    fn latest(&self) -> Option<Sample>;
    /// What each model served since start.
    fn totals(&self) -> Vec<(String, Totals)>;
    /// Each model's last whole minute.
    fn last_minute(&self) -> Vec<ModelMinute>;
}

/// The settings of `config.json`; the defaults when it says nothing.
fn config(view: &ReadView) -> Result<Config, ApiError> {
    let dir = StateDir::new(view.root());
    Ok(dir
        .read_json(&fire_state::RelPath::new(
            fire_state::layout::files::CONFIG,
        )?)?
        .unwrap_or_default())
}

/// The sharing documents' context for this view, at `now`.
fn sharing_of<'a>(
    view: &ReadView,
    dir: &'a StateDir,
    release: Option<&'a fire_kb::Release>,
    now: Timestamp,
) -> Result<Context<'a>, ApiError> {
    // The switch in force: the person's, with an attachment's decision over it (spec F19,
    // D-F19-25).
    let sharing = document::sharing(dir)?;
    let endpoint = send::endpoint(
        view.build().channel,
        view.build().profile == "release",
        sharing.endpoint.as_deref(),
    );
    Ok(Context {
        dir,
        endpoint,
        sharing,
        facts: release.map(|release| release as &dyn ReleaseFacts),
        now,
    })
}

fn release(view: &ReadView) -> Option<std::sync::Arc<fire_kb::Release>> {
    Kb::open(view.root()).ok()?.release().ok().cloned()
}

/// `GET /fire/v1/sharing`.
pub fn sharing(view: &ReadView) -> Result<SharingStatus, ApiError> {
    let dir = StateDir::new(view.root());
    let release = release(view);
    let context = sharing_of(view, &dir, release.as_deref(), Timestamp::now())?;
    Ok(document::status(&context)?)
}

/// `GET /fire/v1/sharing/preview`.
pub fn preview(view: &ReadView) -> Result<SharePreview, ApiError> {
    let dir = StateDir::new(view.root());
    let release = release(view);
    let context = sharing_of(view, &dir, release.as_deref(), Timestamp::now())?;
    Ok(document::preview(&context)?)
}

pub(crate) struct SharingReader;

impl Reader for SharingReader {
    type Document = SharingStatus;

    fn read(&self, view: &ReadView) -> Result<SharingStatus, ApiError> {
        sharing(view)
    }
}

pub(crate) struct PreviewReader;

impl Reader for PreviewReader {
    type Document = SharePreview;

    fn read(&self, view: &ReadView) -> Result<SharePreview, ApiError> {
        preview(view)
    }
}

/// `GET /fire/v1/sharing/receipts`: the newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Receipts {
    /// The receipts, newest first, at most `limit`.
    pub receipts: Vec<Receipt>,
}

/// The query parameters of one route: each named once, each declared.
pub(crate) fn query_pairs<'q>(
    query: Option<&'q str>,
    declared: &[&str],
) -> Result<BTreeMap<&'q str, String>, ApiError> {
    let mut pairs = BTreeMap::new();
    let Some(query) = query else {
        return Ok(pairs);
    };
    if query.is_empty() {
        return Ok(pairs);
    }
    for part in query.split('&') {
        let (name, value) = part
            .split_once('=')
            .ok_or_else(|| ApiError::refused(Reason::QueryInvalid))?;
        if !declared.contains(&name) || value.is_empty() {
            return Err(ApiError::refused(Reason::QueryInvalid));
        }
        // `:` may be sent as `%3A`, as the judged catalog's `device` may; nothing else is
        // decoded, and anything else with a `%` is not a word of the contract.
        let value = value.replace("%3A", ":").replace("%3a", ":");
        if value.contains('%') || pairs.insert(name, value).is_some() {
            return Err(ApiError::refused(Reason::QueryInvalid));
        }
    }
    Ok(pairs)
}

fn number(value: Option<&String>, low: u64, high: u64) -> Result<Option<u64>, ApiError> {
    value
        .map(|value| {
            value
                .parse::<u64>()
                .ok()
                .filter(|number| (low..=high).contains(number) && number.to_string() == *value)
                .ok_or_else(|| ApiError::refused(Reason::QueryInvalid))
        })
        .transpose()
}

/// `GET /fire/v1/sharing/receipts?limit=` (at most 1000, default 100).
pub fn receipts_of(view: &ReadView, query: Option<&str>) -> Result<Receipts, ApiError> {
    let pairs = query_pairs(query, &["limit"])?;
    let limit = number(pairs.get("limit"), 1, 1000)?.unwrap_or(100);
    let dir = StateDir::new(view.root());
    Ok(Receipts {
        receipts: receipts::receipts(&dir, usize::try_from(limit).unwrap_or(100))?,
    })
}

/// `GET /fire/v1/telemetry?cursor=&limit=`: the events after `cursor`, as JSON lines.
pub fn feed(view: &ReadView, query: Option<&str>) -> Result<Vec<u8>, ApiError> {
    let pairs = query_pairs(query, &["cursor", "limit"])?;
    let cursor = number(pairs.get("cursor"), 0, u64::MAX)?;
    let limit = number(pairs.get("limit"), 1, 1000)?.unwrap_or(500);
    let dir = StateDir::new(view.root());
    let lines = events::read(&dir, cursor, usize::try_from(limit).unwrap_or(500))?;
    let mut body = Vec::new();
    for line in lines {
        body.extend(serde_json::to_vec(&line).map_err(|_| ApiError::failed())?);
        body.push(b'\n');
    }
    Ok(body)
}

/// `GET /fire/v1/metrics`: the scrapers' text.
pub fn metrics_text(view: &ReadView) -> Result<Vec<u8>, ApiError> {
    let live = view.telemetry();
    let sample = live.and_then(Live::latest);
    let totals = live.map(Live::totals).unwrap_or_default();
    let last = live.map(Live::last_minute).unwrap_or_default();
    let kb = Kb::open(view.root()).ok().and_then(|kb| {
        let release = kb.release().ok()?;
        Some((release.manifest().channel, release.release()))
    });
    let build = view.build();
    // The instances that are ready now: what is loaded. No endpoint served: not known.
    let loaded = view.endpoint().map(|_| {
        u64::try_from(
            view.services()
                .iter()
                .filter(|status| status.state == fire_types::ServiceState::Ready)
                .count(),
        )
        .unwrap_or(0)
    });
    let text = metrics::render(&metrics::MetricsInput {
        sample: sample.as_ref(),
        totals: &totals,
        last_minute: &last,
        models_loaded: loaded,
        build: metrics::Build {
            version: &build.version,
            channel: build.channel,
            commit: &build.commit,
        },
        kb,
    });
    Ok(text.into_bytes())
}

/// `GET /fire/v1/telemetry/series?metric=&device=|model=&from=&to=` (D-F18-7). The series is
/// keyed by `device` or `model`, never by a parameter named `key`: this server refuses any such
/// parameter as a credential sent in the address (D-F18-40).
pub fn series_of(view: &ReadView, query: Option<&str>) -> Result<SeriesDocument, ApiError> {
    let pairs = query_pairs(query, &["metric", "device", "model", "from", "to"])?;
    let invalid = || ApiError::refused(Reason::QueryInvalid);
    let metric = pairs
        .get("metric")
        .and_then(|name| {
            SeriesMetric::ALL
                .into_iter()
                .find(|metric| metric.as_str() == name)
        })
        .ok_or_else(invalid)?;
    let key = if metric.by_device() {
        pairs.get("device").cloned()
    } else {
        pairs.get("model").cloned()
    };
    let unkeyed = !metric.by_device() && !metric.by_model();
    let stray = (metric.by_device() || unkeyed) && pairs.contains_key("model")
        || (metric.by_model() || unkeyed) && pairs.contains_key("device");
    if stray || unkeyed == key.is_some() {
        return Err(invalid());
    }
    if key.as_deref().is_some_and(|key| {
        key.len() > 128
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b":.#_-".contains(&byte))
    }) {
        return Err(invalid());
    }
    let now = Timestamp::now();
    let moment = |name: &str| -> Result<Option<Timestamp>, ApiError> {
        pairs
            .get(name)
            .map(|text| text.parse::<Timestamp>().map_err(|_| invalid()))
            .transpose()
    };
    let to = moment("to")?.unwrap_or(now);
    let from = moment("from")?.unwrap_or_else(|| {
        fire_telemetry::day::shifted(to, -fire_telemetry::day::HOUR_MS).unwrap_or(to)
    });
    if from > to {
        return Err(invalid());
    }
    let settings = config(view)?.telemetry;
    let dir = StateDir::new(view.root());
    let store = TelemetryStore::new(&dir);
    Ok(series::series(
        &store,
        &settings,
        now,
        &series::SeriesQuery {
            metric,
            key,
            from,
            to,
        },
    )?)
}

/// `GET /fire/v1/usage?days=` (D-F18-23): each UTC day's minutes summed per model.
pub fn usage_of(view: &ReadView, query: Option<&str>) -> Result<UsageDocument, ApiError> {
    let pairs = query_pairs(query, &["days"])?;
    let settings: TelemetrySettings = config(view)?.telemetry;
    let kept = settings.minutes_days;
    let days = number(pairs.get("days"), 1, u64::from(kept.max(1)))?.unwrap_or(u64::from(kept));
    let now = Timestamp::now();
    let from = fire_telemetry::day::shifted(
        fire_telemetry::day::day_start(now),
        -(i128::from(days.saturating_sub(1)) * fire_telemetry::day::DAY_MS),
    )
    .unwrap_or(now);
    let dir = StateDir::new(view.root());
    let minutes = TelemetryStore::new(&dir).minutes(from, now)?;
    // The order of `active.json`: its slots' models, as the endpoint serves them.
    let order: Vec<String> = view.models().into_iter().map(|model| model.model).collect();
    Ok(series::usage_document(&minutes, kept, &order))
}

/// `GET /fire/v1/benchmarks` (`AR-F12-F14-7`): the newest 500 records of
/// `bench/results.jsonl`, in the order written, each line as stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Benchmarks {
    /// The records, oldest first.
    pub records: Vec<BenchRecord>,
    /// How many records the file holds.
    pub total: u64,
}

/// The most records `GET /fire/v1/benchmarks` answers with.
pub const BENCHMARKS_MOST: usize = 500;

/// `GET /fire/v1/benchmarks`.
pub fn benchmarks(view: &ReadView) -> Result<Stored, ApiError> {
    let path = view.root().join(fire_state::layout::files::BENCH_RESULTS);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(StateError::io("read", &path, error).into()),
    };
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let mut whole = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        match serde_json::from_str::<BenchRecord>(line) {
            Ok(_) => whole.push(*line),
            // A last line a writer has not finished is left out.
            Err(_) if index + 1 == lines.len() => break,
            Err(error) => {
                return Err(StateError::Corrupt {
                    path,
                    line: u64::try_from(index + 1).ok(),
                    reason: error.to_string(),
                }
                .into());
            }
        }
    }
    let total = whole.len();
    let newest = &whole[total.saturating_sub(BENCHMARKS_MOST)..];
    let mut body = b"{\"records\":[".to_vec();
    for (index, line) in newest.iter().enumerate() {
        if index > 0 {
            body.push(b',');
        }
        body.extend_from_slice(&crate::documents::runs::without_layout(line.as_bytes()));
    }
    body.extend_from_slice(format!("],\"total\":{total}}}").as_bytes());
    Ok(Stored::new(body))
}

pub(crate) struct BenchmarksReader;

impl crate::route::StoredReader for BenchmarksReader {
    type Describes = Benchmarks;

    fn read(&self, view: &ReadView) -> Result<Stored, ApiError> {
        benchmarks(view)
    }
}

/// A count of 1 to 1000, as a query spells it; the range is checked by the reader.
const LIMIT_PATTERN: &str = "^[1-9][0-9]{0,3}$";
/// A moment in UTC, as a query spells it (`:` may be `%3A`).
const MOMENT_PATTERN: &str =
    "^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}(:|%3A)[0-9]{2}(:|%3A)[0-9]{2}([.][0-9]{1,3})?Z$";

fn parameter(
    name: &str,
    required: bool,
    description: &str,
    schema: &serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "in": "query",
        "required": required,
        "description": description,
        "schema": schema,
    })
}

/// `?limit=` of the receipts.
pub(crate) fn receipts_parameters(_: &mut schemars::SchemaGenerator) -> serde_json::Value {
    serde_json::json!([parameter(
        "limit",
        false,
        "How many receipts, newest first: 1 to 1000. Absent: 100.",
        &serde_json::json!({ "type": "string", "pattern": LIMIT_PATTERN }),
    )])
}

/// `?cursor=&limit=` of the cursor feed (D-F18-5).
pub(crate) fn feed_parameters(_: &mut schemars::SchemaGenerator) -> serde_json::Value {
    serde_json::json!([
        parameter(
            "cursor",
            false,
            "The last `seq` the reader received. Absent: from the oldest event kept.",
            &serde_json::json!({ "type": "string", "pattern": "^[0-9]{1,20}$" }),
        ),
        parameter(
            "limit",
            false,
            "How many events: 1 to 1000. Absent: 500.",
            &serde_json::json!({ "type": "string", "pattern": LIMIT_PATTERN }),
        ),
    ])
}

/// `?metric=&key=&from=&to=` of a series (D-F18-7).
pub(crate) fn series_parameters(generator: &mut schemars::SchemaGenerator) -> serde_json::Value {
    let metric =
        serde_json::to_value(generator.subschema_for::<SeriesMetric>()).unwrap_or_default();
    serde_json::json!([
        parameter("metric", true, "The figure.", &metric),
        parameter(
            "device",
            false,
            "For a `device.` metric, and only for one: the card, by Fire's stable id. `:` may be \
             sent as `%3A`.",
            &serde_json::json!({ "type": "string", "pattern": "^[A-Za-z0-9:.#_-]{1,128}$" }),
        ),
        parameter(
            "model",
            false,
            "For a `usage.` metric, and only for one: the model, by the id it is served under.",
            &serde_json::json!({ "type": "string", "pattern": "^[A-Za-z0-9:.#_-]{1,128}$" }),
        ),
        parameter(
            "from",
            false,
            "The first moment, RFC 3339 in UTC. Absent: an hour before `to`.",
            &serde_json::json!({ "type": "string", "pattern": MOMENT_PATTERN }),
        ),
        parameter(
            "to",
            false,
            "The last moment, RFC 3339 in UTC. Absent: now.",
            &serde_json::json!({ "type": "string", "pattern": MOMENT_PATTERN }),
        ),
    ])
}

/// `?days=` of the usage document (D-F18-23).
pub(crate) fn usage_parameters(_: &mut schemars::SchemaGenerator) -> serde_json::Value {
    serde_json::json!([parameter(
        "days",
        false,
        "How many UTC days, today's included: 1 to `telemetry.minutes_days`. Absent: all kept.",
        &serde_json::json!({ "type": "string", "pattern": "^[1-9][0-9]{0,3}$" }),
    )])
}
