// SPDX-License-Identifier: Apache-2.0
//! UTC days and minutes, read from a [`Timestamp`]: the names of the day files and the
//! boundaries of a minute (spec F18, §3.2). Nothing here reads the clock.

use fire_types::Timestamp;

/// Milliseconds in a minute.
pub const MINUTE_MS: i128 = 60_000;
/// Milliseconds in an hour.
pub const HOUR_MS: i128 = 3_600_000;
/// Milliseconds in a day.
pub const DAY_MS: i128 = 86_400_000;

/// The UTC day of `at`, as a day file is named: `yyyy-mm-dd`.
pub fn day_of(at: Timestamp) -> String {
    at.to_string().chars().take(10).collect()
}

/// Whether `name` is a day file's name: `yyyy-mm-dd.jsonl`. Returns the day.
pub fn day_file(name: &str) -> Option<&str> {
    let day = name.strip_suffix(".jsonl")?;
    let bytes = day.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    shaped.then_some(day)
}

/// The first instant of the minute `at` falls in.
pub fn minute_of(at: Timestamp) -> Timestamp {
    let millis = at.unix_millis();
    let start = millis - millis.rem_euclid(MINUTE_MS);
    moment(start).unwrap_or(at)
}

/// The first instant of the UTC day `at` falls in.
pub fn day_start(at: Timestamp) -> Timestamp {
    let millis = at.unix_millis();
    moment(millis - millis.rem_euclid(DAY_MS)).unwrap_or(at)
}

/// The first instant of the day named `day` (`yyyy-mm-dd`). `None`: not a day.
pub fn start_of_day(day: &str) -> Option<Timestamp> {
    format!("{day}T00:00:00.000Z").parse().ok()
}

/// The instant `millis` after the epoch. `None`: out of range.
pub fn moment(millis: i128) -> Option<Timestamp> {
    Timestamp::from_unix_millis(i64::try_from(millis).ok()?)
}

/// `at` moved by `millis` (which may be negative). `None`: out of range.
pub fn shifted(at: Timestamp, millis: i128) -> Option<Timestamp> {
    moment(at.unix_millis() + millis)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn days_and_minutes_are_utc() {
        let at: Timestamp = "2026-11-16T23:59:59.999Z".parse().unwrap();
        assert_eq!(day_of(at), "2026-11-16");
        assert_eq!(minute_of(at).to_string(), "2026-11-16T23:59:00.000Z");
        assert_eq!(day_start(at).to_string(), "2026-11-16T00:00:00.000Z");
        assert_eq!(
            shifted(at, 1).map(day_of).as_deref(),
            Some("2026-11-17"),
            "the next millisecond is the next day"
        );
        assert_eq!(day_file("2026-11-16.jsonl"), Some("2026-11-16"));
        assert_eq!(day_file("receipts.jsonl"), None);
        assert_eq!(day_file("2026-11-16.json"), None);
        assert_eq!(
            start_of_day("2026-11-16")
                .map(|at| at.to_string())
                .as_deref(),
            Some("2026-11-16T00:00:00.000Z")
        );
    }
}
