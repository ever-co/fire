// SPDX-License-Identifier: Apache-2.0
//! The knowledge base's own timestamp shape (spec F03, §3.3).
//!
//! A bundle's `created` and `expires` are whole seconds with a `Z` suffix, as the knowledge base's
//! compiler writes them from the commit time. They are kept as the exact text that was signed —
//! Fire hashes and verifies the bytes it received and never re-serialises them (Q-F03-9) — with
//! [`KbTimestamp::unix_seconds`] for comparison.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// A point in time as the knowledge base writes it: `2026-11-12T09:00:00Z`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KbTimestamp(String);

/// A string that is not a knowledge-base timestamp.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not a knowledge-base timestamp (YYYY-MM-DDTHH:MM:SSZ): {0}")]
pub struct KbTimestampError(String);

impl KbTimestamp {
    /// The timestamp as it is written, which is the text that was signed.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Seconds since the Unix epoch.
    pub fn unix_seconds(&self) -> i64 {
        // The shape was checked when the value was made, so parsing cannot fail here; a zero
        // would still be the safe answer for an expiry (it is in the past).
        OffsetDateTime::parse(&self.0, &Rfc3339).map_or(0, OffsetDateTime::unix_timestamp)
    }

    /// The timestamp `seconds` after the Unix epoch, in the knowledge base's shape.
    pub fn from_unix_seconds(seconds: i64) -> Option<Self> {
        let at = OffsetDateTime::from_unix_timestamp(seconds).ok()?;
        Some(Self(format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            at.year(),
            u8::from(at.month()),
            at.day(),
            at.hour(),
            at.minute(),
            at.second()
        )))
    }

    fn check(text: &str) -> bool {
        let bytes = text.as_bytes();
        if bytes.len() != 20 {
            return false;
        }
        let digit = |i: usize| bytes[i].is_ascii_digit();
        (0..4).all(digit)
            && bytes[4] == b'-'
            && (5..7).all(digit)
            && bytes[7] == b'-'
            && (8..10).all(digit)
            && bytes[10] == b'T'
            && (11..13).all(digit)
            && bytes[13] == b':'
            && (14..16).all(digit)
            && bytes[16] == b':'
            && (17..19).all(digit)
            && bytes[19] == b'Z'
            && OffsetDateTime::parse(text, &Rfc3339).is_ok()
    }
}

impl FromStr for KbTimestamp {
    type Err = KbTimestampError;

    fn from_str(text: &str) -> Result<Self, KbTimestampError> {
        if Self::check(text) {
            Ok(Self(text.to_owned()))
        } else {
            Err(KbTimestampError(text.to_owned()))
        }
    }
}

impl fmt::Display for KbTimestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for KbTimestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for KbTimestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<'de, str>::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for KbTimestamp {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("KbTimestamp")
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$",
            "description": "UTC, RFC 3339, whole seconds, `Z` suffix, as the knowledge base writes it.",
        })
    }
}

/// A date without a time: `2026-11-12`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KbDate(String);

impl KbDate {
    /// The date as it is written.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for KbDate {
    type Err = KbTimestampError;

    fn from_str(text: &str) -> Result<Self, KbTimestampError> {
        let bytes = text.as_bytes();
        let shaped = bytes.len() == 10
            && bytes[4] == b'-'
            && bytes[7] == b'-'
            && (0..10).all(|i| i == 4 || i == 7 || bytes[i].is_ascii_digit());
        if shaped && KbTimestamp::check(&format!("{text}T00:00:00Z")) {
            Ok(Self(text.to_owned()))
        } else {
            Err(KbTimestampError(text.to_owned()))
        }
    }
}

impl fmt::Display for KbDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for KbDate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for KbDate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<'de, str>::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for KbDate {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("KbDate")
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": r"^[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])$",
            "description": "A calendar date, as the knowledge base writes it.",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_text_that_was_signed() {
        let at: KbTimestamp = "2026-11-12T09:00:00Z".parse().unwrap();
        assert_eq!(at.as_str(), "2026-11-12T09:00:00Z");
        assert_eq!(
            serde_json::to_string(&at).unwrap(),
            "\"2026-11-12T09:00:00Z\""
        );
        assert_eq!(at.unix_seconds(), 1_794_474_000);
        assert_eq!(KbTimestamp::from_unix_seconds(1_794_474_000), Some(at));
    }

    #[test]
    fn refuses_anything_but_whole_seconds_in_utc() {
        for bad in [
            "2026-11-12T09:00:00.000Z",
            "2026-11-12T09:00:00+02:00",
            "2026-11-12 09:00:00Z",
            "2026-11-12T09:00:00",
            "2026-13-12T09:00:00Z",
            "2026-11-32T09:00:00Z",
            "",
        ] {
            assert!(bad.parse::<KbTimestamp>().is_err(), "{bad}");
        }
    }

    #[test]
    fn dates_are_dates() {
        assert_eq!(
            "2026-11-01".parse::<KbDate>().unwrap().as_str(),
            "2026-11-01"
        );
        for bad in [
            "2026-11-1",
            "2026-11-31",
            "2026-11-01T00:00:00Z",
            "11-01-2026",
        ] {
            assert!(bad.parse::<KbDate>().is_err(), "{bad}");
        }
    }
}
