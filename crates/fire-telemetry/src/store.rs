// SPDX-License-Identifier: Apache-2.0
//! The day files of local telemetry, their cap and their retention (spec F18, §3.2, D-F18-4).
//!
//! Samples, minutes and events are record files of F01 (D-F01-31), one per UTC day, written by
//! the lock holder through `fire-state`. A day's sample file is capped: past the cap, that day's
//! samples stop and the caller writes one event saying so; minutes and events go on. Files older
//! than their window are deleted at the day's turn and at start; a window of 0 keeps nothing of
//! that kind and nothing of it is written.

use fire_state::{RecordFile, RelPath, StateDir, StateError, StateLock, layout};
use fire_types::telemetry::{Minute, Sample};
use fire_types::{TelemetrySettings, Timestamp};
use serde::de::DeserializeOwned;

use crate::day;

/// The most one day's sample file may hold, in bytes (D-F18-4).
pub const DAY_FILE_CAP: u64 = 64 * 1024 * 1024;

/// What became of a line handed to the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appended {
    /// It was written.
    Written,
    /// The day's file is at its cap: it was not written. `first`: this is the first line the
    /// cap refused today, so the caller writes the one event that says so.
    Capped {
        /// Whether this is the day's first refusal.
        first: bool,
    },
    /// Its window is 0: nothing of its kind is kept.
    NotKept,
}

/// One kind of day file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `telemetry/samples/`.
    Samples,
    /// `telemetry/minutes/`.
    Minutes,
    /// `telemetry/events/`.
    Events,
}

impl Kind {
    /// The folder, under the state root.
    pub const fn folder(self) -> &'static str {
        match self {
            Self::Samples => layout::files::TELEMETRY_SAMPLES,
            Self::Minutes => layout::files::TELEMETRY_MINUTES,
            Self::Events => layout::files::TELEMETRY_EVENTS,
        }
    }
}

/// The day file of `kind` for `day`.
pub fn day_path(kind: Kind, day: &str) -> Result<RelPath, StateError> {
    RelPath::new(&format!("{}/{day}.jsonl", kind.folder()))
}

/// The days that have a file of `kind`, oldest first.
pub fn days(dir: &StateDir, kind: Kind) -> Result<Vec<String>, StateError> {
    let folder = RelPath::new(kind.folder())?;
    let mut days: Vec<String> = dir
        .file_names(&folder)?
        .iter()
        .filter_map(|name| day::day_file(name).map(str::to_owned))
        .collect();
    days.sort_unstable();
    Ok(days)
}

/// Every whole line of `kind` of `day`; a torn last line is left out (D-F18-8).
pub fn read_day<T: DeserializeOwned>(
    dir: &StateDir,
    kind: Kind,
    day: &str,
) -> Result<Vec<T>, StateError> {
    Ok(RecordFile::new(dir, day_path(kind, day)?).read()?.0)
}

/// The telemetry files of one state root.
#[derive(Debug)]
pub struct TelemetryStore<'dir> {
    dir: &'dir StateDir,
    cap: u64,
    /// The day the cap last refused a sample, so the event is written once.
    capped: Option<String>,
}

impl<'dir> TelemetryStore<'dir> {
    /// The store of `dir`, with the cap of D-F18-4.
    pub const fn new(dir: &'dir StateDir) -> Self {
        Self {
            dir,
            cap: DAY_FILE_CAP,
            capped: None,
        }
    }

    /// The same, with another cap: for tests.
    #[must_use]
    pub const fn with_cap(mut self, cap: u64) -> Self {
        self.cap = cap;
        self
    }

    /// The state root.
    pub const fn dir(&self) -> &'dir StateDir {
        self.dir
    }

    /// Adds one sample to its day's file, unless the day is at its cap or samples are not kept.
    pub fn append_sample(
        &mut self,
        lock: &StateLock,
        sample: &Sample,
        settings: &TelemetrySettings,
    ) -> Result<Appended, StateError> {
        if settings.samples_hours == 0 {
            return Ok(Appended::NotKept);
        }
        let day = day::day_of(sample.at);
        let rel = day_path(Kind::Samples, &day)?;
        if self.dir.file_size(&rel)?.unwrap_or(0) >= self.cap {
            let first = self.capped.as_deref() != Some(day.as_str());
            self.capped = Some(day);
            return Ok(Appended::Capped { first });
        }
        RecordFile::new(self.dir, rel).append(lock, sample)?;
        Ok(Appended::Written)
    }

    /// Adds one minute to its day's file, unless minutes are not kept.
    pub fn append_minute(
        &self,
        lock: &StateLock,
        minute: &Minute,
        settings: &TelemetrySettings,
    ) -> Result<Appended, StateError> {
        if settings.minutes_days == 0 {
            return Ok(Appended::NotKept);
        }
        let rel = day_path(Kind::Minutes, &day::day_of(minute.at))?;
        RecordFile::new(self.dir, rel).append(lock, minute)?;
        Ok(Appended::Written)
    }

    /// The samples taken from `from` to `to`, both included, oldest first.
    pub fn samples(&self, from: Timestamp, to: Timestamp) -> Result<Vec<Sample>, StateError> {
        let mut out = Vec::new();
        for day in days_between(self.dir, Kind::Samples, from, to)? {
            let lines: Vec<Sample> = read_day(self.dir, Kind::Samples, &day)?;
            out.extend(
                lines
                    .into_iter()
                    .filter(|line| line.at >= from && line.at <= to),
            );
        }
        Ok(out)
    }

    /// The minutes that began from `from` to `to`, both included, oldest first.
    pub fn minutes(&self, from: Timestamp, to: Timestamp) -> Result<Vec<Minute>, StateError> {
        let mut out = Vec::new();
        for day in days_between(self.dir, Kind::Minutes, from, to)? {
            let lines: Vec<Minute> = read_day(self.dir, Kind::Minutes, &day)?;
            out.extend(
                lines
                    .into_iter()
                    .filter(|line| line.at >= from && line.at <= to),
            );
        }
        Ok(out)
    }

    /// Deletes the files older than their window at `now` (D-F18-4), and returns them. The
    /// newest event file is kept while events are, so that `seq` goes on after a long pause.
    pub fn prune(
        &self,
        lock: &StateLock,
        now: Timestamp,
        settings: &TelemetrySettings,
    ) -> Result<Vec<String>, StateError> {
        let mut removed = Vec::new();
        let today = day::day_start(now).unix_millis();
        let samples_from = now.unix_millis() - i128::from(settings.samples_hours) * day::HOUR_MS;
        for day in days(self.dir, Kind::Samples)? {
            let Some(start) = day::start_of_day(&day) else {
                continue;
            };
            let ends = start.unix_millis() + day::DAY_MS;
            if settings.samples_hours == 0 || ends <= samples_from {
                removed.push(self.remove(lock, Kind::Samples, &day)?);
            }
        }
        for (kind, window) in [
            (Kind::Minutes, settings.minutes_days),
            (Kind::Events, settings.events_days),
        ] {
            let kept_from = today - i128::from(window.saturating_sub(1)) * day::DAY_MS;
            let all = days(self.dir, kind)?;
            let newest = all.last().cloned();
            for day in all {
                let Some(start) = day::start_of_day(&day) else {
                    continue;
                };
                let keep_newest =
                    kind == Kind::Events && window > 0 && newest.as_ref() == Some(&day);
                if window == 0 || (start.unix_millis() < kept_from && !keep_newest) {
                    removed.push(self.remove(lock, kind, &day)?);
                }
            }
        }
        Ok(removed)
    }

    fn remove(&self, lock: &StateLock, kind: Kind, day: &str) -> Result<String, StateError> {
        let rel = day_path(kind, day)?;
        self.dir.remove_file(lock, &rel)?;
        Ok(rel.as_str().to_owned())
    }
}

/// The days of `kind` that have a file and may hold a line from `from` to `to`.
fn days_between(
    dir: &StateDir,
    kind: Kind,
    from: Timestamp,
    to: Timestamp,
) -> Result<Vec<String>, StateError> {
    let (first, last) = (day::day_of(from), day::day_of(to));
    Ok(days(dir, kind)?
        .into_iter()
        .filter(|day| *day >= first && *day <= last)
        .collect())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use fire_types::telemetry::CpuReading;

    use super::*;

    pub(crate) fn root() -> (tempfile::TempDir, StateDir, StateLock) {
        let temp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(temp.path());
        let lock = StateLock::acquire(temp.path(), "test", "0.0.0").unwrap();
        (temp, dir, lock)
    }

    fn sample(at: &str) -> Sample {
        Sample {
            at: at.parse().unwrap(),
            interval_ms: 10_000,
            cpu: Some(CpuReading {
                busy_percent: Some(1.0),
            }),
            memory: None,
            devices: Vec::new(),
            services: Vec::new(),
            storage: None,
            replayed: false,
        }
    }

    fn minute(at: &str) -> Minute {
        crate::sample::summarise(at.parse().unwrap(), &[])
    }

    #[test]
    fn a3_files_older_than_their_window_go_at_the_turn_and_at_start() {
        let (_temp, dir, lock) = root();
        let mut store = TelemetryStore::new(&dir);
        let settings = TelemetrySettings {
            samples_hours: 24,
            minutes_days: 2,
            ..TelemetrySettings::default()
        };
        for at in [
            "2026-11-13T10:00:00.000Z",
            "2026-11-14T10:00:00.000Z",
            "2026-11-15T10:00:00.000Z",
        ] {
            assert_eq!(
                store.append_sample(&lock, &sample(at), &settings).unwrap(),
                Appended::Written
            );
            store.append_minute(&lock, &minute(at), &settings).unwrap();
        }
        // At the turn of the 16th: samples of the 14th ended more than 24 hours ago only at
        // the 16th's start for the 13th; the minutes keep two days, the 15th and the 16th.
        let turn: Timestamp = "2026-11-16T00:00:00.000Z".parse().unwrap();
        let removed = store.prune(&lock, turn, &settings).unwrap();
        assert_eq!(
            removed,
            [
                "telemetry/samples/2026-11-13.jsonl",
                "telemetry/samples/2026-11-14.jsonl",
                "telemetry/minutes/2026-11-13.jsonl",
                "telemetry/minutes/2026-11-14.jsonl",
            ]
        );
        assert_eq!(days(&dir, Kind::Samples).unwrap(), ["2026-11-15"]);
        assert_eq!(days(&dir, Kind::Minutes).unwrap(), ["2026-11-15"]);

        // A window of 0 keeps none, and nothing of that kind is written any more.
        let none = TelemetrySettings {
            samples_hours: 0,
            minutes_days: 0,
            ..settings
        };
        store.prune(&lock, turn, &none).unwrap();
        assert_eq!(days(&dir, Kind::Samples).unwrap().len(), 0);
        assert_eq!(days(&dir, Kind::Minutes).unwrap().len(), 0);
        assert_eq!(
            store
                .append_sample(&lock, &sample("2026-11-16T00:00:10.000Z"), &none)
                .unwrap(),
            Appended::NotKept
        );
        assert_eq!(
            store
                .append_minute(&lock, &minute("2026-11-16T00:00:00.000Z"), &none)
                .unwrap(),
            Appended::NotKept
        );
    }

    #[test]
    fn a3_a_day_at_its_cap_stops_its_samples_and_says_so_once() {
        let (_temp, dir, lock) = root();
        let mut store = TelemetryStore::new(&dir).with_cap(200);
        let settings = TelemetrySettings::default();
        let mut outcomes = Vec::new();
        for second in 10..16 {
            let at = format!("2026-11-16T10:00:{second}.000Z");
            outcomes.push(store.append_sample(&lock, &sample(&at), &settings).unwrap());
        }
        assert_eq!(outcomes[0], Appended::Written);
        let refused: Vec<_> = outcomes
            .iter()
            .filter(|outcome| matches!(outcome, Appended::Capped { .. }))
            .collect();
        assert_ne!(refused.len(), 0);
        assert_eq!(*refused[0], Appended::Capped { first: true });
        assert!(
            refused[1..]
                .iter()
                .all(|outcome| **outcome == Appended::Capped { first: false })
        );
        // The minutes go on.
        assert_eq!(
            store
                .append_minute(&lock, &minute("2026-11-16T10:00:00.000Z"), &settings)
                .unwrap(),
            Appended::Written
        );
        // The next day starts a new file.
        assert_eq!(
            store
                .append_sample(&lock, &sample("2026-11-17T00:00:00.000Z"), &settings)
                .unwrap(),
            Appended::Written
        );
    }

    #[test]
    fn samples_and_minutes_are_read_back_by_range() {
        let (_temp, dir, lock) = root();
        let mut store = TelemetryStore::new(&dir);
        let settings = TelemetrySettings::default();
        for at in [
            "2026-11-15T23:59:50.000Z",
            "2026-11-16T00:00:00.000Z",
            "2026-11-16T00:00:10.000Z",
        ] {
            store.append_sample(&lock, &sample(at), &settings).unwrap();
        }
        let got = store
            .samples(
                "2026-11-15T23:59:55.000Z".parse().unwrap(),
                "2026-11-16T00:00:10.000Z".parse().unwrap(),
            )
            .unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].at.to_string(), "2026-11-16T00:00:00.000Z");
    }
}
