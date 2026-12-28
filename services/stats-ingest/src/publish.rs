// SPDX-License-Identifier: Apache-2.0
//! The daily job's files (spec F18, D-F18-18 steps 1–4 and 6): a day's rows, outliers moved
//! out, the rest appended to the knowledge base's checkout, and the pull request's body.
//!
//! Steps 5 and 7 — the commit on `stats/<environment>/<day>`, the push, the pull request, its
//! rebuild when it no longer merges — are `git`'s and the code host's, run by the scheduled
//! job's script (`deploy/publish.sh`). The two policy numbers are the knowledge base's
//! (`stats.bucket_min_rows`, `stats.outlier_mad`, `KR-81`), never constants of this service: a
//! release that states neither moves no row out, and the report says so.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

use fire_types::kb::bench::{ResultRow, RowMeasurement};
use serde_json::Value;

use crate::store::{self, IngestStore, Published, RejectedRow};

/// The knowledge base's outlier rule.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutlierPolicy {
    /// A bucket smaller than this keeps every row.
    pub bucket_min_rows: usize,
    /// A row further than this many median absolute deviations from its bucket's median is
    /// moved out.
    pub outlier_mad: f64,
}

/// The outlier rule a release's thresholds state (`stats` in `policy/thresholds.yaml`).
/// `None`: it states none.
pub fn policy_of(thresholds_extra: &BTreeMap<String, Value>) -> Option<OutlierPolicy> {
    let stats = thresholds_extra.get("stats")?;
    Some(OutlierPolicy {
        bucket_min_rows: usize::try_from(stats.get("bucket_min_rows")?.as_u64()?).ok()?,
        outlier_mad: stats.get("outlier_mad")?.as_f64()?,
    })
}

/// What one day's job did: counts only, never a row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    /// The day.
    pub day: String,
    /// Rows appended, by family.
    pub families: BTreeMap<String, u64>,
    /// Rows moved out, by code.
    pub rejected: BTreeMap<String, u64>,
    /// The files of the checkout that changed.
    pub files: Vec<String>,
    /// Whether the outlier rule was applied: `false` when the release states none.
    pub outlier_rule: bool,
}

impl Report {
    /// The pull request's body: counts per family and rejected counts per code.
    pub fn body(&self) -> String {
        let total: u64 = self.families.values().sum();
        let mut body = format!(
            "Shared result rows received on {} ({total} rows).\n\n",
            self.day
        );
        body.push_str("| Family | Rows |\n|---|---|\n");
        for (family, rows) in &self.families {
            let _ = writeln!(body, "| {family} | {rows} |");
        }
        if self.rejected.is_empty() {
            body.push_str("\nNo row was moved out.\n");
        } else {
            body.push_str("\n| Moved out | Rows |\n|---|---|\n");
            for (code, rows) in &self.rejected {
                let _ = writeln!(body, "| {code} | {rows} |");
            }
        }
        if !self.outlier_rule {
            body.push_str(
                "\nThe release states no outlier rule (`stats.bucket_min_rows`, \
                 `stats.outlier_mad`): every row was kept.\n",
            );
        }
        body
    }
}

/// The family a row's file is under: its hardware class's first word.
pub fn family(row: &ResultRow) -> String {
    row.hardware
        .class
        .split(['.', '-'])
        .next()
        .unwrap_or("unknown")
        .to_owned()
}

/// The bucket a measurement is pooled in (D-F18-18 step 1).
fn bucket(row: &ResultRow, measurement: &RowMeasurement) -> String {
    let device = row
        .hardware
        .gpus
        .first()
        .map_or(row.hardware.cpu.model.as_str(), |gpu| gpu.model.as_str());
    // The file: a curated model's pin, or a tier candidate's repository and path on the hub
    // (spec F18, D-F18-54), which no pin id can be: it holds a slash.
    let file = row
        .model
        .artifact
        .clone()
        .unwrap_or_else(|| row.model.name());
    format!(
        "{device}|{}|{}|{}|{}|{}|{:?}|{:?}",
        row.engine.id,
        row.engine.build,
        row.engine.backend.as_str(),
        file,
        measurement.test.as_str(),
        measurement.tokens,
        measurement.depth
    )
}

fn figure(measurement: &RowMeasurement) -> Option<f64> {
    measurement.tps.or(measurement.ms).or(measurement.value)
}

fn median(values: &mut [f64]) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let half = values.len() / 2;
    match values.len() {
        0 => None,
        count if count % 2 == 1 => values.get(half).copied(),
        _ => Some(f64::midpoint(values[half - 1], values[half])),
    }
}

/// Every row the checkout already holds under `results/rows/`.
pub fn repository_rows(checkout: &Path) -> io::Result<Vec<ResultRow>> {
    let mut rows = Vec::new();
    let base = checkout.join("results").join("rows");
    let Ok(families) = fs::read_dir(&base) else {
        return Ok(rows);
    };
    for family in families {
        let family = family?.path();
        if !family.is_dir() {
            continue;
        }
        for file in fs::read_dir(&family)? {
            let file = file?.path();
            if file.extension().is_some_and(|ext| ext == "jsonl") {
                rows.extend(store::read_lines::<ResultRow>(&file)?);
            }
        }
    }
    Ok(rows)
}

/// Runs steps 1–4 and 6 for `day`: reads its rows, moves outliers out, appends the rest to the
/// checkout at `checkout`, writes the pull request's body to `published/<day>.md`, and records
/// the day as published.
pub fn publish(
    store: &IngestStore,
    checkout: &Path,
    day: &str,
    policy: Option<OutlierPolicy>,
) -> io::Result<Report> {
    let rows = store.incoming(day)?;
    let mut report = Report {
        day: day.to_owned(),
        outlier_rule: policy.is_some(),
        ..Report::default()
    };

    // 1 and 2: the buckets, over the repository's rows and the day's, and the outliers.
    let mut outliers: Vec<bool> = vec![false; rows.len()];
    if let Some(policy) = policy {
        let existing = repository_rows(checkout)?;
        let mut pools: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        for row in existing.iter().chain(&rows) {
            for measurement in &row.measurements {
                if let Some(value) = figure(measurement) {
                    pools
                        .entry(bucket(row, measurement))
                        .or_default()
                        .push(value);
                }
            }
        }
        let mut spread: BTreeMap<String, (f64, f64)> = BTreeMap::new();
        for (key, values) in &mut pools {
            if values.len() < policy.bucket_min_rows {
                continue;
            }
            let Some(middle) = median(values) else {
                continue;
            };
            let mut deviations: Vec<f64> =
                values.iter().map(|value| (value - middle).abs()).collect();
            if let Some(mad) = median(&mut deviations)
                && mad > 0.0
            {
                spread.insert(key.clone(), (middle, mad));
            }
        }
        for (index, row) in rows.iter().enumerate() {
            outliers[index] = row.measurements.iter().any(|measurement| {
                let Some(value) = figure(measurement) else {
                    return false;
                };
                spread
                    .get(&bucket(row, measurement))
                    .is_some_and(|(middle, mad)| (value - middle).abs() > policy.outlier_mad * mad)
            });
        }
    }
    let mut kept = Vec::new();
    let mut moved = Vec::new();
    for (row, outlier) in rows.into_iter().zip(outliers) {
        if outlier {
            moved.push(RejectedRow {
                code: "OUTLIER".to_owned(),
                row,
            });
        } else {
            kept.push(row);
        }
    }
    if !moved.is_empty() {
        store.write_rejected(day, &moved)?;
        report.rejected.insert(
            "OUTLIER".to_owned(),
            u64::try_from(moved.len()).unwrap_or(u64::MAX),
        );
    }

    // 3: appended under their family and month, sorted by `row_id`.
    kept.sort_by(|one, other| one.row_id.cmp(&other.row_id));
    let mut files: BTreeMap<(String, String), String> = BTreeMap::new();
    for row in &kept {
        let month: String = row.submitted.as_str().chars().take(7).collect();
        let family = family(row);
        *report.families.entry(family.clone()).or_default() += 1;
        let text = files.entry((family, month)).or_default();
        text.push_str(&serde_json::to_string(row).map_err(io::Error::other)?);
        text.push('\n');
    }
    for ((family, month), text) in files {
        let folder = checkout.join("results").join("rows").join(&family);
        fs::create_dir_all(&folder)?;
        let path = folder.join(format!("{month}.jsonl"));
        let mut existing = fs::read_to_string(&path).unwrap_or_default();
        if !existing.is_empty() && !existing.ends_with('\n') {
            existing.push('\n');
        }
        existing.push_str(&text);
        fs::write(&path, existing)?;
        report
            .files
            .push(format!("results/rows/{family}/{month}.jsonl"));
    }

    // The body, and 6: the day is recorded as published.
    fs::write(
        store.root().join("published").join(format!("{day}.md")),
        report.body(),
    )?;
    let mut published = store.published(day)?.unwrap_or_default();
    day.clone_into(&mut published.day);
    published.rows = u64::try_from(kept.len()).unwrap_or(u64::MAX);
    published.rejected = u64::try_from(moved.len()).unwrap_or(u64::MAX);
    store.record_published(&Published { ..published })?;
    Ok(report)
}
