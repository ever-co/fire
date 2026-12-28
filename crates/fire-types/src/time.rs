// SPDX-License-Identifier: Apache-2.0
//! Timestamps: UTC, RFC 3339, millisecond precision, `Z` suffix (spec F01, D-F01-8).

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

const NANOS_PER_MILLI: i128 = 1_000_000;

/// A point in time, always in UTC and cut to whole milliseconds.
///
/// Written as `2026-11-13T10:04:11.250Z`. Local time is never written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Timestamp(OffsetDateTime);

/// A string that is not an RFC 3339 timestamp.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not an RFC 3339 timestamp: {0}")]
pub struct TimestampError(String);

impl Timestamp {
    /// The current time.
    pub fn now() -> Self {
        Self::normalise(OffsetDateTime::now_utc())
    }

    /// The time `millis` milliseconds after the Unix epoch, if it can be represented.
    pub fn from_unix_millis(millis: i64) -> Option<Self> {
        OffsetDateTime::from_unix_timestamp_nanos(i128::from(millis) * NANOS_PER_MILLI)
            .ok()
            .map(Self)
    }

    /// Milliseconds since the Unix epoch.
    pub fn unix_millis(&self) -> i128 {
        self.0.unix_timestamp_nanos() / NANOS_PER_MILLI
    }

    /// Moves to UTC and drops everything below a millisecond.
    fn normalise(at: OffsetDateTime) -> Self {
        let utc = at.to_offset(UtcOffset::UTC);
        let nanos = utc.unix_timestamp_nanos();
        let cut = nanos - nanos.rem_euclid(NANOS_PER_MILLI);
        Self(OffsetDateTime::from_unix_timestamp_nanos(cut).unwrap_or(utc))
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let at = self.0;
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            at.year(),
            u8::from(at.month()),
            at.day(),
            at.hour(),
            at.minute(),
            at.second(),
            at.millisecond()
        )
    }
}

impl FromStr for Timestamp {
    type Err = TimestampError;

    fn from_str(input: &str) -> Result<Self, TimestampError> {
        OffsetDateTime::parse(input, &Rfc3339)
            .map(Self::normalise)
            .map_err(|_| TimestampError(input.to_owned()))
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<'de, str>::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for Timestamp {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Timestamp")
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "format": "date-time",
            "description": "UTC, RFC 3339, millisecond precision, `Z` suffix.",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_in_utc_with_milliseconds() {
        let at = Timestamp::from_unix_millis(1_794_571_451_250).unwrap();
        assert_eq!(at.to_string(), "2026-11-13T12:04:11.250Z");
        assert_eq!(at.unix_millis(), 1_794_571_451_250);
    }

    #[test]
    fn parsing_moves_to_utc_and_cuts_to_milliseconds() {
        let at: Timestamp = "2026-11-13T12:04:11.250999+02:00".parse().unwrap();
        assert_eq!(at.to_string(), "2026-11-13T10:04:11.250Z");
        let whole: Timestamp = "2026-11-13T10:04:11Z".parse().unwrap();
        assert_eq!(whole.to_string(), "2026-11-13T10:04:11.000Z");
    }

    #[test]
    fn round_trips_through_json() {
        let at = Timestamp::now();
        let json = serde_json::to_string(&at).unwrap();
        assert_eq!(serde_json::from_str::<Timestamp>(&json).unwrap(), at);
    }

    #[test]
    fn refuses_what_is_not_a_timestamp() {
        assert!("yesterday".parse::<Timestamp>().is_err());
        assert!("2026-11-13 10:04:11".parse::<Timestamp>().is_err());
        assert!(serde_json::from_str::<Timestamp>("17").is_err());
    }
}
