// SPDX-License-Identifier: Apache-2.0
//! The ingest's contract (spec F18, D-F18-13, D-F18-17, D-F18-22): its limits, the licence a
//! completed row is given under, and how a row's id is made.

use fire_telemetry::share::scrub::{canonical, hex};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// The most a body may be, in bytes.
pub const BODY_MAX: usize = 256 * 1024;

/// The most rows one sender may send in an hour.
pub const ROWS_PER_HOUR: u32 = 120;

/// The licence a shared row is given under unless the deployment names another.
pub const DEFAULT_LICENCE: &str = "CC-BY-4.0";

/// The path rows are posted to.
pub const ROWS_PATH: &str = "/v1/rows";

/// The path that says the ingest is up.
pub const HEALTH_PATH: &str = "/v1/health";

/// A completed row's id (D-F18-17 step 4): `u` and the first 24 hexadecimal characters of the
/// SHA-256 of the shared row's canonical JSON, so the same row twice is one row.
pub fn row_id(shared: &Value) -> String {
    let digest = Sha256::digest(canonical(shared).as_bytes());
    format!("u{}", &hex(&digest)[..24])
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_row_id_does_not_depend_on_the_order_of_keys() {
        let one = json!({ "a": 1, "b": { "c": 2, "d": [1, 2] } });
        let other: Value = serde_json::from_str(r#"{"b":{"d":[1,2],"c":2},"a":1}"#).unwrap();
        assert_eq!(row_id(&one), row_id(&other));
        assert_eq!(row_id(&one).len(), 25);
        assert!(row_id(&one).starts_with('u'));
        assert_ne!(row_id(&one), row_id(&json!({ "a": 2 })));
    }
}
