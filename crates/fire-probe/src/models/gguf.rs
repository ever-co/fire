// SPDX-License-Identifier: Apache-2.0
//! The header of a single-file model with a typed metadata block (spec F02, D-F02-23).
//!
//! Written here rather than taken from a crate because the probe must read a **bounded prefix**
//! of the file and stop: the metadata block and the tensor index, never a weight. Every length in
//! the file is attacker-controlled, so every one of them is checked against a cap before a byte
//! is allocated.
//!
//! The declared file type is kept exactly as the file declares it and is never translated into a
//! quantisation name by a table in code: that table is knowledge-base data.

// A binary format is read as the bytes define it: signed and unsigned values of every width,
// and a weight count that becomes a ratio. The casts are the format, not a slip.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_possible_truncation
)]

use std::collections::BTreeMap;

/// The magic the format starts with.
const MAGIC: &[u8; 4] = b"GGUF";
/// More metadata entries than this is a malformed file, not a model.
const MAX_ENTRIES: u64 = 100_000;
/// More tensors than this is a malformed file.
const MAX_TENSORS: u64 = 1_000_000;
/// The longest string the header may hold, so a bad length cannot ask for a gibibyte.
const MAX_STRING: u64 = 64 * 1024 * 1024;
/// The longest array the header may hold.
const MAX_ARRAY: u64 = 16 * 1024 * 1024;
/// How much of the file the reader ever looks at.
pub const MAX_HEADER_BYTES: u64 = 16 * 1024 * 1024;

/// Why a file is not a model of this format.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GgufError {
    /// It does not start with the magic.
    #[error("not a file of this format")]
    NotThisFormat,
    /// The version is one this reader does not know.
    #[error("version {0} is not one this build reads")]
    Version(u32),
    /// The bytes ran out before the header did.
    #[error("the header is cut short")]
    Truncated,
    /// A length in the header is past what any real model needs.
    #[error("a length in the header is past the cap this reader allows")]
    OverCap,
    /// A value's type is not one the format defines.
    #[error("the header holds a value of a type this format does not define")]
    BadValue,
}

/// What the reader keeps from the header.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GgufHeader {
    /// The format version the file declares.
    pub version: u32,
    /// How many tensors it holds.
    pub tensor_count: u64,
    /// The architecture it declares. An opaque slug: the knowledge base gives it meaning.
    pub architecture: Option<String>,
    /// The name it declares.
    pub name: Option<String>,
    /// The file type it declares, as a number, exactly as declared.
    pub file_type: Option<u32>,
    /// The trained context length.
    pub context_length: Option<u64>,
    /// The number of blocks.
    pub block_count: Option<u64>,
    /// The embedding length.
    pub embedding_length: Option<u64>,
    /// The attention head count.
    pub head_count: Option<u64>,
    /// The key-value head count.
    pub head_count_kv: Option<u64>,
    /// Which shard this is, where the file says.
    pub split_index: Option<u32>,
    /// How many shards there are, where the file says.
    pub split_count: Option<u32>,
    /// How many weights the tensors hold in total, which is what bits per weight is derived from.
    pub parameter_count: u64,
    /// How many bytes of the file the reader looked at.
    pub bytes_read: usize,
}

impl GgufHeader {
    /// Bits per weight, derived from the file's size and the weights it holds.
    pub fn bits_per_weight(&self, file_size_bytes: u64) -> Option<f64> {
        (self.parameter_count > 0)
            .then(|| file_size_bytes as f64 * 8.0 / self.parameter_count as f64)
    }
}

/// Reads the header of a model file from a prefix of its bytes.
pub fn parse(bytes: &[u8]) -> Result<GgufHeader, GgufError> {
    let mut reader = Reader::new(bytes);
    if reader.take(4)? != MAGIC {
        return Err(GgufError::NotThisFormat);
    }
    let version = reader.u32()?;
    if !(1..=3).contains(&version) {
        return Err(GgufError::Version(version));
    }
    let tensor_count = reader.u64()?;
    let entries = reader.u64()?;
    if tensor_count > MAX_TENSORS || entries > MAX_ENTRIES {
        return Err(GgufError::OverCap);
    }

    let mut values: BTreeMap<String, Value> = BTreeMap::new();
    for _ in 0..entries {
        let key = reader.string()?;
        let value = reader.value()?;
        values.insert(key, value);
    }

    let architecture = values.get("general.architecture").and_then(Value::text);
    let prefix = architecture.clone().unwrap_or_else(|| "general".to_owned());
    let number = |key: &str| values.get(key).and_then(Value::number);

    let mut header = GgufHeader {
        version,
        tensor_count,
        name: values.get("general.name").and_then(Value::text),
        file_type: number("general.file_type").and_then(|value| u32::try_from(value).ok()),
        context_length: number(&format!("{prefix}.context_length")),
        block_count: number(&format!("{prefix}.block_count")),
        embedding_length: number(&format!("{prefix}.embedding_length")),
        head_count: number(&format!("{prefix}.attention.head_count")),
        head_count_kv: number(&format!("{prefix}.attention.head_count_kv")),
        split_index: number("split.no").and_then(|value| u32::try_from(value).ok()),
        split_count: number("split.count").and_then(|value| u32::try_from(value).ok()),
        architecture,
        parameter_count: 0,
        bytes_read: 0,
    };

    // The tensor index: a name, its shape, its type and its offset. The weights themselves start
    // after it and are never read.
    for _ in 0..tensor_count {
        let _name = reader.string()?;
        let dimensions = reader.u32()?;
        if u64::from(dimensions) > 8 {
            return Err(GgufError::OverCap);
        }
        let mut elements: u64 = 1;
        for _ in 0..dimensions {
            elements = elements.saturating_mul(reader.u64()?);
        }
        let _kind = reader.u32()?;
        let _offset = reader.u64()?;
        header.parameter_count = header.parameter_count.saturating_add(elements);
    }

    header.bytes_read = reader.offset;
    Ok(header)
}

/// A value of the header, kept only in the shapes the probe reads.
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Number(u64),
    Signed(i64),
    Float(f64),
    Text(String),
    Other,
}

impl Value {
    fn text(&self) -> Option<String> {
        match self {
            Self::Text(text) => Some(text.clone()),
            _ => None,
        }
    }

    fn number(&self) -> Option<u64> {
        match self {
            Self::Number(value) => Some(*value),
            Self::Signed(value) => u64::try_from(*value).ok(),
            Self::Float(value) if *value >= 0.0 => Some(*value as u64),
            _ => None,
        }
    }
}

/// A cursor that refuses to read past the bytes it was given.
struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], GgufError> {
        let end = self.offset.checked_add(count).ok_or(GgufError::OverCap)?;
        let slice = self
            .bytes
            .get(self.offset..end)
            .ok_or(GgufError::Truncated)?;
        self.offset = end;
        Ok(slice)
    }

    fn u32(&mut self) -> Result<u32, GgufError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, GgufError> {
        let bytes = self.take(8)?;
        let mut value = [0u8; 8];
        value.copy_from_slice(bytes);
        Ok(u64::from_le_bytes(value))
    }

    fn string(&mut self) -> Result<String, GgufError> {
        let length = self.u64()?;
        if length > MAX_STRING {
            return Err(GgufError::OverCap);
        }
        let bytes = self.take(usize::try_from(length).map_err(|_| GgufError::OverCap)?)?;
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    fn value(&mut self) -> Result<Value, GgufError> {
        let kind = self.u32()?;
        self.value_of_type(kind, true)
    }

    fn value_of_type(&mut self, kind: u32, arrays: bool) -> Result<Value, GgufError> {
        Ok(match kind {
            // A byte and a boolean are read the same way; what they mean is the caller's.
            0 | 7 => Value::Number(u64::from(self.take(1)?[0])),
            1 => Value::Signed(i64::from(self.take(1)?[0] as i8)),
            2 => {
                let bytes = self.take(2)?;
                Value::Number(u64::from(u16::from_le_bytes([bytes[0], bytes[1]])))
            }
            3 => {
                let bytes = self.take(2)?;
                Value::Signed(i64::from(i16::from_le_bytes([bytes[0], bytes[1]])))
            }
            4 => Value::Number(u64::from(self.u32()?)),
            5 => Value::Signed(i64::from(self.u32()? as i32)),
            6 => Value::Float(f64::from(f32::from_bits(self.u32()?))),
            8 => Value::Text(self.string()?),
            9 if arrays => {
                let element = self.u32()?;
                let count = self.u64()?;
                if count > MAX_ARRAY {
                    return Err(GgufError::OverCap);
                }
                for _ in 0..count {
                    self.value_of_type(element, false)?;
                }
                Value::Other
            }
            10 => Value::Number(self.u64()?),
            11 => Value::Signed(self.u64()? as i64),
            12 => Value::Float(f64::from_bits(self.u64()?)),
            _ => return Err(GgufError::BadValue),
        })
    }
}

#[cfg(test)]
pub(crate) mod fixture {
    //! Builds files of this format, so the reader is tested against bytes and not against a mock.

    /// A value of the header, in the shapes a test needs.
    pub(crate) enum Entry<'a> {
        Text(&'a str, &'a str),
        U32(&'a str, u32),
        U64(&'a str, u64),
        Array(&'a str),
    }

    fn string(text: &str, out: &mut Vec<u8>) {
        out.extend_from_slice(&(text.len() as u64).to_le_bytes());
        out.extend_from_slice(text.as_bytes());
    }

    /// One file: the magic, the counts, the entries and one tensor of `elements` weights.
    pub(crate) fn build(version: u32, entries: &[Entry<'_>], tensors: &[(&str, u64)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"GGUF");
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u64).to_le_bytes());
        for entry in entries {
            match entry {
                Entry::Text(key, value) => {
                    string(key, &mut out);
                    out.extend_from_slice(&8u32.to_le_bytes());
                    string(value, &mut out);
                }
                Entry::U32(key, value) => {
                    string(key, &mut out);
                    out.extend_from_slice(&4u32.to_le_bytes());
                    out.extend_from_slice(&value.to_le_bytes());
                }
                Entry::U64(key, value) => {
                    string(key, &mut out);
                    out.extend_from_slice(&10u32.to_le_bytes());
                    out.extend_from_slice(&value.to_le_bytes());
                }
                Entry::Array(key) => {
                    string(key, &mut out);
                    out.extend_from_slice(&9u32.to_le_bytes());
                    out.extend_from_slice(&8u32.to_le_bytes()); // of strings
                    out.extend_from_slice(&3u64.to_le_bytes());
                    for text in ["a", "b", "c"] {
                        string(text, &mut out);
                    }
                }
            }
        }
        for (name, elements) in tensors {
            string(name, &mut out);
            out.extend_from_slice(&1u32.to_le_bytes());
            out.extend_from_slice(&elements.to_le_bytes());
            out.extend_from_slice(&15u32.to_le_bytes());
            out.extend_from_slice(&0u64.to_le_bytes());
        }
        // The weights, which the reader must never touch.
        out.extend(std::iter::repeat_n(0xabu8, 4096));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{Entry, build};
    use super::*;

    fn example() -> Vec<u8> {
        build(
            3,
            &[
                Entry::Text("general.architecture", "llama"),
                Entry::Text("general.name", "Example 8B"),
                Entry::U32("general.file_type", 15),
                Entry::U32("llama.context_length", 131_072),
                Entry::U32("llama.block_count", 32),
                Entry::U32("llama.embedding_length", 4096),
                Entry::U32("llama.attention.head_count", 32),
                Entry::U32("llama.attention.head_count_kv", 8),
                Entry::Array("tokenizer.ggml.tokens"),
            ],
            &[("token_embd.weight", 1_000_000), ("output.weight", 500_000)],
        )
    }

    #[test]
    fn the_header_gives_what_a_memory_estimate_needs() {
        let header = parse(&example()).unwrap();
        assert_eq!(header.version, 3);
        assert_eq!(header.architecture.as_deref(), Some("llama"));
        assert_eq!(header.name.as_deref(), Some("Example 8B"));
        assert_eq!(header.file_type, Some(15));
        assert_eq!(header.context_length, Some(131_072));
        assert_eq!(header.block_count, Some(32));
        assert_eq!(header.embedding_length, Some(4096));
        assert_eq!(header.head_count, Some(32));
        assert_eq!(header.head_count_kv, Some(8));
        assert_eq!(header.tensor_count, 2);
        assert_eq!(header.parameter_count, 1_500_000);
    }

    #[test]
    fn nothing_past_the_tensor_index_is_read() {
        let bytes = example();
        let header = parse(&bytes).unwrap();
        // The fixture pads the file with 4 096 bytes of weights; none of them is read.
        assert_eq!(header.bytes_read, bytes.len() - 4096);
    }

    #[test]
    fn bits_per_weight_comes_from_the_file_and_not_from_a_table_of_names() {
        let header = parse(&example()).unwrap();
        // 1.5 million weights in a 750 000-byte file is four bits each.
        let bits = header.bits_per_weight(750_000).unwrap();
        assert!((bits - 4.0).abs() < 0.001);
        assert_eq!(GgufHeader::default().bits_per_weight(1), None);
    }

    #[test]
    fn a_file_of_another_format_is_refused() {
        assert_eq!(
            parse(b"not a model at all").unwrap_err(),
            GgufError::NotThisFormat
        );
        assert_eq!(parse(&[]).unwrap_err(), GgufError::Truncated);
    }

    #[test]
    fn a_version_this_build_does_not_read_is_refused() {
        let bytes = build(99, &[], &[]);
        assert_eq!(parse(&bytes).unwrap_err(), GgufError::Version(99));
    }

    #[test]
    fn a_cut_file_is_refused_rather_than_guessed() {
        let bytes = example();
        assert_eq!(parse(&bytes[..40]).unwrap_err(), GgufError::Truncated);
    }

    #[test]
    fn a_length_past_the_cap_is_refused_instead_of_allocated() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&u64::MAX.to_le_bytes()); // tensors
        bytes.extend_from_slice(&u64::MAX.to_le_bytes()); // entries
        assert_eq!(parse(&bytes).unwrap_err(), GgufError::OverCap);

        // A string that claims to be larger than any model's metadata.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&0u64.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&(MAX_STRING + 1).to_le_bytes());
        assert_eq!(parse(&bytes).unwrap_err(), GgufError::OverCap);
    }

    #[test]
    fn a_value_type_the_format_does_not_define_is_refused() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"GGUF");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&0u64.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.push(b'k');
        bytes.extend_from_slice(&77u32.to_le_bytes());
        assert_eq!(parse(&bytes).unwrap_err(), GgufError::BadValue);
    }

    #[test]
    fn a_shard_says_which_one_it_is() {
        let bytes = build(
            3,
            &[
                Entry::Text("general.architecture", "qwen3"),
                Entry::U32("split.no", 0),
                Entry::U32("split.count", 9),
                Entry::U64("qwen3.block_count", 48),
            ],
            &[],
        );
        let header = parse(&bytes).unwrap();
        assert_eq!(header.split_index, Some(0));
        assert_eq!(header.split_count, Some(9));
        assert_eq!(header.block_count, Some(48));
    }
}
