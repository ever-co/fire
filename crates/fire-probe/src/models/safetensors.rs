// SPDX-License-Identifier: Apache-2.0
//! The header of a tensor file with a JSON header (spec F02, D-F02-23).
//!
//! Eight bytes of length, then a JSON object naming every tensor with its data type, its shape
//! and where it sits. The probe reads the header and stops; the tensors themselves are never
//! touched. The length is checked against the file's own size first, so a wrong number cannot ask
//! for an allocation the machine does not have.

use std::collections::BTreeMap;

use serde::Deserialize;

/// The longest header this reader will read.
pub const MAX_HEADER_BYTES: u64 = 100 * 1024 * 1024;
/// How many bytes of the file the caller must hand over before the parser can start.
pub const LENGTH_PREFIX: usize = 8;

/// Why a file is not a tensor file of this format.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SafetensorsError {
    /// There are not even eight bytes.
    #[error("the file is too short to hold a header length")]
    Truncated,
    /// The header is longer than the file, or longer than the cap.
    #[error("the header length is not possible for this file")]
    BadLength,
    /// The header is not a JSON object naming tensors.
    #[error("the header is not an object of tensors")]
    BadHeader,
}

/// What the reader keeps from the header.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SafetensorsHeader {
    /// How many tensors the file holds.
    pub tensor_count: u64,
    /// How many weights they hold in total.
    pub parameter_count: u64,
    /// The data types used, so a reader can see a mixed-precision file.
    pub dtypes: Vec<String>,
    /// Anything the file's own metadata block says. Free text, never branched on.
    pub metadata: BTreeMap<String, String>,
    /// How many bytes of the file the reader looked at.
    pub bytes_read: usize,
}

/// How long the header is, from the first eight bytes of the file.
pub fn header_length(prefix: &[u8], file_size_bytes: u64) -> Result<u64, SafetensorsError> {
    let bytes = prefix
        .get(..LENGTH_PREFIX)
        .ok_or(SafetensorsError::Truncated)?;
    let mut value = [0u8; LENGTH_PREFIX];
    value.copy_from_slice(bytes);
    let length = u64::from_le_bytes(value);
    if length == 0
        || length > MAX_HEADER_BYTES
        || length.saturating_add(LENGTH_PREFIX as u64) > file_size_bytes
    {
        return Err(SafetensorsError::BadLength);
    }
    Ok(length)
}

/// Reads the header from the file's first bytes.
pub fn parse(bytes: &[u8], file_size_bytes: u64) -> Result<SafetensorsHeader, SafetensorsError> {
    let length = header_length(bytes, file_size_bytes)?;
    let end = LENGTH_PREFIX
        .checked_add(usize::try_from(length).map_err(|_| SafetensorsError::BadLength)?)
        .ok_or(SafetensorsError::BadLength)?;
    let json = bytes
        .get(LENGTH_PREFIX..end)
        .ok_or(SafetensorsError::Truncated)?;

    let document: BTreeMap<String, serde_json::Value> =
        serde_json::from_slice(json).map_err(|_| SafetensorsError::BadHeader)?;

    let mut header = SafetensorsHeader {
        bytes_read: end,
        ..SafetensorsHeader::default()
    };
    let mut dtypes: Vec<String> = Vec::new();
    for (name, value) in document {
        if name == "__metadata__" {
            if let Ok(fields) = serde_json::from_value::<BTreeMap<String, String>>(value) {
                header.metadata = fields;
            }
            continue;
        }
        let Ok(tensor) = serde_json::from_value::<Tensor>(value) else {
            continue;
        };
        header.tensor_count += 1;
        let elements = tensor.shape.iter().copied().fold(1u64, u64::saturating_mul);
        header.parameter_count = header.parameter_count.saturating_add(elements);
        if !dtypes.contains(&tensor.dtype) {
            dtypes.push(tensor.dtype);
        }
    }
    if header.tensor_count == 0 && header.metadata.is_empty() {
        return Err(SafetensorsError::BadHeader);
    }
    dtypes.sort();
    header.dtypes = dtypes;
    Ok(header)
}

#[derive(Debug, Deserialize)]
struct Tensor {
    dtype: String,
    #[serde(default)]
    shape: Vec<u64>,
}

/// What a sibling settings file says about how a model was quantised.
///
/// The field is read and kept as the file writes it; what it means is knowledge-base data.
pub fn quantisation_from_config(config: &str) -> Option<String> {
    let document: serde_json::Value = serde_json::from_str(config).ok()?;
    if let Some(method) = document
        .get("quantization_config")
        .and_then(|value| value.get("quant_method"))
        .and_then(serde_json::Value::as_str)
    {
        return Some(method.to_owned());
    }
    // A model prepared for a shared-memory machine states its width and group size instead.
    let quantisation = document.get("quantization")?;
    let bits = quantisation.get("bits")?.as_u64()?;
    let group = quantisation
        .get("group_size")
        .and_then(serde_json::Value::as_u64);
    Some(match group {
        Some(group) => format!("{bits}-bit, group {group}"),
        None => format!("{bits}-bit"),
    })
}

#[cfg(test)]
pub(crate) mod fixture {
    //! Builds files of this format for the tests.

    /// A file whose header is `json`, padded with `data_bytes` of weights.
    pub(crate) fn build(json: &str, data_bytes: usize) -> Vec<u8> {
        let mut out = (json.len() as u64).to_le_bytes().to_vec();
        out.extend_from_slice(json.as_bytes());
        out.extend(std::iter::repeat_n(0xcdu8, data_bytes));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::build;
    use super::*;

    const HEADER: &str = r#"{"__metadata__":{"format":"pt"},
        "model.layers.0.weight":{"dtype":"BF16","shape":[4096,4096],"data_offsets":[0,33554432]},
        "model.layers.1.weight":{"dtype":"F8_E4M3","shape":[4096,1024],"data_offsets":[33554432,37748736]}}"#;

    #[test]
    fn the_header_gives_the_tensors_and_their_types() {
        let bytes = build(HEADER, 64);
        let header = parse(&bytes, bytes.len() as u64).unwrap();
        assert_eq!(header.tensor_count, 2);
        assert_eq!(header.parameter_count, 4096 * 4096 + 4096 * 1024);
        assert_eq!(header.dtypes, ["BF16", "F8_E4M3"]);
        assert_eq!(
            header.metadata.get("format").map(String::as_str),
            Some("pt")
        );
    }

    #[test]
    fn nothing_past_the_header_is_read() {
        let bytes = build(HEADER, 4096);
        let header = parse(&bytes, bytes.len() as u64).unwrap();
        assert_eq!(header.bytes_read, LENGTH_PREFIX + HEADER.len());
        assert!(header.bytes_read < bytes.len());
    }

    #[test]
    fn a_header_longer_than_the_file_is_refused() {
        let bytes = build(HEADER, 0);
        assert_eq!(parse(&bytes, 32).unwrap_err(), SafetensorsError::BadLength);
        let mut claims_too_much = u64::MAX.to_le_bytes().to_vec();
        claims_too_much.extend_from_slice(b"{}");
        assert_eq!(
            parse(&claims_too_much, 10).unwrap_err(),
            SafetensorsError::BadLength
        );
    }

    #[test]
    fn a_header_that_is_not_an_object_is_refused() {
        let bytes = build("[1,2,3]", 0);
        assert_eq!(
            parse(&bytes, bytes.len() as u64).unwrap_err(),
            SafetensorsError::BadHeader
        );
        let bytes = build("{}", 0);
        assert_eq!(
            parse(&bytes, bytes.len() as u64).unwrap_err(),
            SafetensorsError::BadHeader
        );
    }

    #[test]
    fn a_file_too_short_to_hold_a_length_is_refused() {
        assert_eq!(
            parse(&[1, 2, 3], 3).unwrap_err(),
            SafetensorsError::Truncated
        );
    }

    #[test]
    fn a_settings_file_says_how_the_model_was_quantised() {
        assert_eq!(
            quantisation_from_config(r#"{"quantization_config":{"quant_method":"awq","bits":4}}"#)
                .as_deref(),
            Some("awq")
        );
        assert_eq!(
            quantisation_from_config(r#"{"quantization":{"group_size":64,"bits":4}}"#).as_deref(),
            Some("4-bit, group 64")
        );
        assert_eq!(quantisation_from_config(r#"{"model_type":"llama"}"#), None);
        assert_eq!(quantisation_from_config("not json"), None);
    }
}
