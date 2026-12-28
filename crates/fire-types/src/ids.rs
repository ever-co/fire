// SPDX-License-Identifier: Apache-2.0
//! Typed ids of the form `<prefix>_<ULID>` (spec F01, D-F01-2).
//!
//! One type per kind, so a run id cannot be passed where a machine id is expected.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use ulid::Ulid;

/// Length of the ULID part of an id.
const ULID_LEN: usize = 26;

/// Why a string is not a valid id.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IdError {
    /// The string does not start with the prefix of the expected kind.
    #[error("expected an id that starts with `{expected}_`")]
    WrongPrefix {
        /// The prefix the caller asked for.
        expected: &'static str,
    },
    /// The part after the prefix is not a ULID.
    #[error("the part after `{expected}_` must be a 26-character ULID")]
    InvalidUlid {
        /// The prefix the caller asked for.
        expected: &'static str,
    },
}

/// Parses `<prefix>_<ULID>`; the ULID may be in either case.
fn parse_prefixed(input: &str, prefix: &'static str) -> Result<Ulid, IdError> {
    let rest = input
        .strip_prefix(prefix)
        .and_then(|rest| rest.strip_prefix('_'))
        .ok_or(IdError::WrongPrefix { expected: prefix })?;
    let invalid = IdError::InvalidUlid { expected: prefix };
    if rest.len() != ULID_LEN || !rest.bytes().enumerate().all(|(i, b)| is_ulid_byte(i, b)) {
        return Err(invalid);
    }
    Ulid::from_string(&rest.to_ascii_uppercase()).map_err(|_| invalid)
}

/// Crockford base 32 without the look-alike aliases; the first character carries only 3 bits.
fn is_ulid_byte(index: usize, byte: u8) -> bool {
    let upper = byte.to_ascii_uppercase();
    let in_alphabet = upper.is_ascii_digit()
        || (upper.is_ascii_uppercase() && !matches!(upper, b'I' | b'L' | b'O' | b'U'));
    in_alphabet && (index > 0 || upper <= b'7')
}

macro_rules! typed_id {
    ($(#[$meta:meta])* $name:ident, $prefix:literal) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(Ulid);

        impl $name {
            /// The prefix that marks this kind of id.
            pub const PREFIX: &'static str = $prefix;

            /// Creates a new id from the current time and the system's random source.
            pub fn generate() -> Self {
                Self(Ulid::generate())
            }

            /// Wraps an existing ULID.
            pub const fn from_ulid(ulid: Ulid) -> Self {
                Self(ulid)
            }

            /// The ULID part of the id.
            pub const fn ulid(&self) -> Ulid {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}_{}", $prefix, self.0)
            }
        }

        impl FromStr for $name {
            type Err = IdError;

            fn from_str(input: &str) -> Result<Self, IdError> {
                parse_prefixed(input, $prefix).map(Self)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = Cow::<'de, str>::deserialize(deserializer)?;
                text.parse().map_err(serde::de::Error::custom)
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                Cow::Borrowed(stringify!($name))
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                json_schema!({
                    "type": "string",
                    "pattern": concat!("^", $prefix, "_[0-7][0-9A-HJKMNP-TV-Z]{25}$"),
                })
            }
        }
    };
}

typed_id!(
    /// Identifies one machine. Created once, with the install record.
    MachineId,
    "mch"
);
typed_id!(
    /// Identifies one run (setup, change, tune, update, undo, uninstall).
    RunId,
    "run"
);
typed_id!(
    /// Identifies one plan of a run.
    PlanId,
    "pln"
);
typed_id!(
    /// Identifies one supervised service.
    ServiceId,
    "svc"
);
typed_id!(
    /// Identifies one installed or adopted model.
    ModelId,
    "mdl"
);
typed_id!(
    /// Identifies one benchmark result.
    BenchmarkId,
    "bch"
);
typed_id!(
    /// Identifies one data-plane API key (never the key's value).
    KeyId,
    "key"
);
typed_id!(
    /// Identifies one long operation the local API accepted and carries on (spec F12,
    /// D-F12-62): a sync, a measurement, a sign-in or an undo. It lives in the server's memory
    /// and names no file.
    OperationId,
    "op"
);
typed_id!(
    /// Identifies one job the model endpoint keeps for a model that answers later (spec F11,
    /// D-F11-47): its folder is `jobs/<job_id>/`. Never the engine's own id of the job.
    JobId,
    "job"
);
typed_id!(
    /// Identifies one start of a `fire serve` (spec F01, D-F01-50; spec F12, `AR-F12-F16-2`): made
    /// when the server starts and held in its memory only, so that a client can tell the server it
    /// opened a session on from a server started since, without comparing process ids.
    ServerId,
    "srv"
);

typed_id!(
    /// Identifies one attachment of this machine to a controller (spec F19, D-F19-2): new at
    /// every attach, so that the log tells two attachments to the same controller apart.
    AttachmentId,
    "att"
);

/// A slug owned by the knowledge base: an engine, a model, a recipe, an artifact.
///
/// Opaque here. The knowledge-base client (spec F03) is what gives it meaning.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct KbRef(pub String);

impl KbRef {
    /// The slug as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for KbRef {
    fn from(slug: &str) -> Self {
        Self(slug.to_owned())
    }
}

impl fmt::Display for KbRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_text_and_json() {
        let id = RunId::generate();
        let text = id.to_string();
        assert!(text.starts_with("run_"));
        assert_eq!(text.len(), 4 + ULID_LEN);
        assert_eq!(text.parse::<RunId>().unwrap(), id);

        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{text}\""));
        assert_eq!(serde_json::from_str::<RunId>(&json).unwrap(), id);
    }

    #[test]
    fn output_is_upper_case_and_lower_case_is_accepted() {
        let id: MachineId = "mch_01jd3w5n8q0000000000000000".parse().unwrap();
        assert_eq!(id.to_string(), "mch_01JD3W5N8Q0000000000000000");
    }

    #[test]
    fn another_kinds_prefix_is_refused() {
        let run = RunId::generate().to_string();
        assert_eq!(
            run.parse::<MachineId>(),
            Err(IdError::WrongPrefix { expected: "mch" })
        );
        assert_eq!(
            "MCH_01JD3W5N8Q0000000000000000".parse::<MachineId>(),
            Err(IdError::WrongPrefix { expected: "mch" })
        );
        assert!(serde_json::from_str::<MachineId>(&format!("\"{run}\"")).is_err());
    }

    #[test]
    fn a_malformed_ulid_is_refused() {
        let invalid = Err(IdError::InvalidUlid { expected: "pln" });
        // Too short, a character outside the alphabet, a first character that overflows.
        assert_eq!("pln_01JD3W5N8Q".parse::<PlanId>(), invalid);
        assert_eq!("pln_01JD3W5N8Q000000000000000U".parse::<PlanId>(), invalid);
        assert_eq!("pln_01JD3W5N8Q000000000000000L".parse::<PlanId>(), invalid);
        assert_eq!("pln_81JD3W5N8Q0000000000000000".parse::<PlanId>(), invalid);
        assert_eq!("pln_".parse::<PlanId>(), invalid);
    }

    #[test]
    fn every_kind_has_its_own_prefix() {
        let prefixes = [
            MachineId::PREFIX,
            RunId::PREFIX,
            PlanId::PREFIX,
            ServiceId::PREFIX,
            ModelId::PREFIX,
            BenchmarkId::PREFIX,
            KeyId::PREFIX,
            OperationId::PREFIX,
            JobId::PREFIX,
            ServerId::PREFIX,
            AttachmentId::PREFIX,
        ];
        assert_eq!(
            prefixes,
            [
                "mch", "run", "pln", "svc", "mdl", "bch", "key", "op", "job", "srv", "att"
            ]
        );
        let job: JobId = "job_01JD3W5N8Q0000000000000007".parse().unwrap();
        assert_eq!(job.to_string(), "job_01JD3W5N8Q0000000000000007");
        assert_eq!(
            "key_01JD3W5N8Q0000000000000007".parse::<JobId>(),
            Err(IdError::WrongPrefix { expected: "job" })
        );
        let server = ServerId::generate();
        assert!(server.to_string().starts_with("srv_"));
        assert_eq!(server.to_string().parse::<ServerId>(), Ok(server));
    }

    #[test]
    fn ids_sort_by_creation_time() {
        let earlier = RunId::from_ulid(Ulid::from_parts(1_000, 7));
        let later = RunId::from_ulid(Ulid::from_parts(2_000, 3));
        assert!(earlier < later);
        assert!(earlier.to_string() < later.to_string());
    }
}
