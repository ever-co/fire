// SPDX-License-Identifier: Apache-2.0
//! Telemetry and sharing over the socket (spec F18, A-F18-4 … A-F18-7, A-F18-17, A-F18-18;
//! F14's `AR-F12-F14-7`, `-10`, `-11`). Each document is compared with what `fire-telemetry`
//! returns for the same state root, called directly.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use fire_state::{RecordFile, RelPath, StateDir, StateLock, layout};
use fire_telemetry::store::TelemetryStore;
use fire_telemetry::{EventLog, events};
use fire_types::telemetry::{
    CpuReading, Minute, ModelMinute, Sample, StatusCounts, TelemetryEventKind,
};
use fire_types::{Object, TelemetrySettings, Timestamp};
use serde_json::{Value, json};
use support::{admin_token, get, quick, serve, state_root};

fn now() -> Timestamp {
    Timestamp::now()
}

fn shifted(at: Timestamp, ms: i128) -> Timestamp {
    fire_telemetry::day::shifted(at, ms).unwrap()
}

/// Writes ten minutes of samples and minutes ending now, and three events.
fn fill(root: &std::path::Path) -> Timestamp {
    let dir = StateDir::new(root);
    let lock = StateLock::acquire(root, "test", "0.0.0").unwrap();
    let settings = TelemetrySettings::default();
    let mut store = TelemetryStore::new(&dir);
    let end = fire_telemetry::day::minute_of(now());
    let start = shifted(end, -10 * 60_000);
    for tick in 0..60 {
        let sample = Sample {
            at: shifted(start, i128::from(tick) * 10_000),
            interval_ms: 10_000,
            cpu: Some(CpuReading {
                busy_percent: Some(20.0),
            }),
            memory: None,
            devices: Vec::new(),
            services: Vec::new(),
            storage: None,
            replayed: false,
        };
        store.append_sample(&lock, &sample, &settings).unwrap();
    }
    for minute in 0..10 {
        let at = shifted(start, i128::from(minute) * 60_000);
        let mut usage = fire_telemetry::usage::blank("qwen");
        usage.requests = StatusCounts {
            ok: 2,
            client: 1,
            server: 0,
            upstream: 0,
        };
        let record = Minute {
            usage: vec![ModelMinute { ..usage }],
            ..fire_telemetry::sample::summarise(at, &[])
        };
        store.append_minute(&lock, &record, &settings).unwrap();
    }
    let mut log = EventLog::open(&dir).unwrap();
    for _ in 0..3 {
        log.append(
            &dir,
            &lock,
            &settings,
            now(),
            TelemetryEventKind::Service,
            Object::new(),
        )
        .unwrap();
    }
    end
}

#[test]
fn a17_the_sharing_documents_are_the_ones_fire_share_prints() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let status = get(server.port(), "/fire/v1/sharing", &admin);
    assert_eq!(status.status, 200, "{}", status.body);
    let status = status.json();
    assert_eq!(status["results"], json!(true), "on by default");
    assert!(
        status.get("shown_at").is_none(),
        "never shown: nothing is sent"
    );
    assert_eq!(status["queued"], json!(0));
    assert!(status["what"].as_str().unwrap().contains("nothing else"));
    let preview = get(server.port(), "/fire/v1/sharing/preview", &admin).json();
    assert_eq!(preview["envelopes"], json!([]));
    let receipts = get(server.port(), "/fire/v1/sharing/receipts?limit=5", &admin);
    assert_eq!(receipts.status, 200);
    assert_eq!(receipts.json()["receipts"], json!([]));
    for bad in [
        "limit=0",
        "limit=1001",
        "limit=x",
        "other=1",
        "limit=1&limit=2",
    ] {
        let refused = get(
            server.port(),
            &format!("/fire/v1/sharing/receipts?{bad}"),
            &admin,
        );
        assert_eq!(refused.status, 400, "{bad}");
        assert_eq!(refused.reason(), "QUERY_INVALID", "{bad}");
    }
    server.stop();
}

#[test]
fn a4_the_cursor_feed_is_json_lines_after_the_cursor() {
    let root = state_root();
    fill(root.path());
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let feed = get(server.port(), "/fire/v1/telemetry?cursor=1&limit=1", &admin);
    assert_eq!(feed.status, 200, "{}", feed.body);
    assert_eq!(feed.header("content-type"), Some("application/x-ndjson"));
    let lines: Vec<Value> = feed
        .body
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["seq"], json!(2));
    let direct = events::read(&StateDir::new(root.path()), Some(1), 1).unwrap();
    assert_eq!(lines[0], serde_json::to_value(&direct[0]).unwrap());
    let refused = get(server.port(), "/fire/v1/telemetry?cursor=-1", &admin);
    assert_eq!(refused.reason(), "QUERY_INVALID");
    server.stop();
}

#[test]
fn a6_a_series_is_read_by_its_query_and_a_wrong_one_is_refused() {
    let root = state_root();
    let end = fill(root.path());
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let from = shifted(end, -10 * 60_000).to_string().replace(':', "%3A");
    let to = end.to_string().replace(':', "%3A");
    let series = get(
        server.port(),
        &format!("/fire/v1/telemetry/series?metric=cpu.busy_percent&from={from}&to={to}"),
        &admin,
    );
    assert_eq!(series.status, 200, "{}", series.body);
    let series = series.json();
    assert_eq!(series["source"], json!("samples"));
    assert_eq!(series["points"].as_array().unwrap().len(), 60);
    let usage = get(
        server.port(),
        &format!("/fire/v1/telemetry/series?metric=usage.requests&model=qwen&from={from}&to={to}"),
        &admin,
    );
    assert_eq!(usage.status, 200, "{}", usage.body);
    let usage = usage.json();
    assert_eq!(usage["source"], json!("minutes"));
    assert_eq!(usage["points"][0][1], json!(3.0));
    for bad in [
        "metric=gpu.busy",
        "metric=device.power_watts",
        "metric=cpu.busy_percent&model=qwen",
        "metric=usage.requests&device=cpu",
        "metric=cpu.busy_percent&from=yesterday",
    ] {
        let refused = get(
            server.port(),
            &format!("/fire/v1/telemetry/series?{bad}"),
            &admin,
        );
        assert_eq!(refused.reason(), "QUERY_INVALID", "{bad}");
    }
    // A parameter named `key` is refused before it is read: a credential in the address.
    let refused = get(
        server.port(),
        "/fire/v1/telemetry/series?metric=usage.requests&key=qwen",
        &admin,
    );
    assert_eq!(refused.reason(), "CREDENTIAL_IN_URL");
    server.stop();
}

#[test]
fn a18_usage_sums_each_day_per_model() {
    let root = state_root();
    fill(root.path());
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let usage = get(server.port(), "/fire/v1/usage?days=1", &admin);
    assert_eq!(usage.status, 200, "{}", usage.body);
    let usage = usage.json();
    assert_eq!(usage["kept_days"], json!(30));
    let today: u64 = usage["days"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|day| day["model"] == json!("qwen"))
        .map(|day| day["requests"].as_u64().unwrap())
        .sum();
    // Ten minutes of three requests; those of the minutes before today's start are not today's.
    assert!(today <= 30 && today > 0, "{today}");
    assert_eq!(
        get(server.port(), "/fire/v1/usage?days=31", &admin).reason(),
        "QUERY_INVALID"
    );
    server.stop();
}

#[test]
fn a5_the_metrics_are_text_for_scrapers_with_no_line_for_an_absent_figure() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let metrics = get(server.port(), "/fire/v1/metrics", &admin);
    assert_eq!(metrics.status, 200, "{}", metrics.body);
    assert!(
        metrics
            .header("content-type")
            .unwrap()
            .starts_with("text/plain; version=0.0.4")
    );
    assert!(metrics.body.contains("fire_build_info{"));
    // No sampler runs in this server: no figure of the machine, and no line for one.
    assert!(!metrics.body.contains("fire_cpu_busy_percent"));
    assert!(!metrics.body.contains("fire_gpu_"));
    assert_eq!(
        get(server.port(), "/fire/v1/metrics?x=1", &admin).reason(),
        "QUERY_INVALID"
    );
    server.stop();
}

#[test]
fn the_benchmarks_are_the_newest_records_as_stored() {
    let root = state_root();
    let dir = StateDir::new(root.path());
    let lock = StateLock::acquire(root.path(), "test", "0.0.0").unwrap();
    let file = RecordFile::new(&dir, RelPath::new(layout::files::BENCH_RESULTS).unwrap());
    let record = json!({
        "schema_version": 1, "record_id": "rec_01M7DVN1935KKKNQWYB8BGXVGC",
        "at": "2026-11-14T10:00:00.000Z",
        "service_id": fire_types::ServiceId::generate().to_string(), "profile": "bench.one",
        "require": { "held": "not_required" },
        "load": { "at": "2026-11-14T10:00:00.000Z", "window_ms": 900, "logical_processors": 4 },
        "tests": [{ "test": "load", "sent_is_estimate": false, "absent": "NOT_A_REQUEST" }],
        "no_row": { "code": "NOTHING_MEASURED" }
    });
    file.append(&lock, &record).unwrap();
    let mut current = record.clone();
    let install = fire_state::inspect(root.path()).unwrap().install.unwrap();
    current["machine_id"] = json!(install.machine_id);
    current["record_id"] = json!("rec_01M7DVN1935KKKNQWYB8BGXVGD");
    file.append(&lock, &current).unwrap();
    drop(lock);
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let benchmarks = get(server.port(), "/fire/v1/benchmarks", &admin);
    assert_eq!(benchmarks.status, 200, "{}", benchmarks.body);
    let benchmarks = benchmarks.json();
    assert_eq!(benchmarks["total"], json!(2));
    assert_eq!(benchmarks["records"][0], record);
    assert_eq!(benchmarks["records"][1], current);
    server.stop();
}

#[test]
fn a7_no_route_of_f18_answers_without_a_token() {
    let root = state_root();
    let server = serve(root.path(), quick());
    for path in [
        "/fire/v1/sharing",
        "/fire/v1/sharing/preview",
        "/fire/v1/sharing/receipts",
        "/fire/v1/metrics",
        "/fire/v1/telemetry",
        "/fire/v1/telemetry/series?metric=cpu.busy_percent",
        "/fire/v1/usage",
        "/fire/v1/benchmarks",
    ] {
        let refused = get(server.port(), path, "not-a-token");
        assert_eq!(refused.status, 401, "{path}");
    }
    server.stop();
}
