// SPDX-License-Identifier: Apache-2.0
//! The bundle archive: a zstd frame around a ustar archive (spec F03, §3.5).
//!
//! The ustar reader is this crate's own, about a hundred lines over 512-byte blocks, because
//! "regular files only, safe paths only, bounded" has to be explicit rather than a library's
//! default. Nothing here touches the file system: an archive becomes a map in memory, and only
//! what the manifest signed is ever written out (spec F03, D-F03-17).

use std::collections::BTreeMap;
use std::io::Read;

use crate::error::RejectReason;

/// One block of a tar archive.
const BLOCK: usize = 512;

/// How much the decoder is allowed to produce beyond the unpacked limit before it gives up: the
/// tar framing itself (headers and padding) is not part of the files' bytes.
const TAR_OVERHEAD_ALLOWANCE: u64 = 64 * 1024 * 1024;

/// What a reader accepts. The values are the knowledge base's own limits (spec F03, §3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The archive itself.
    pub max_archive_bytes: u64,
    /// Every file together, once unpacked.
    pub max_unpacked_bytes: u64,
    /// One file.
    pub max_file_bytes: u64,
    /// How many entries there may be.
    pub max_entries: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_archive_bytes: 256 * 1024 * 1024,
            max_unpacked_bytes: 1024 * 1024 * 1024,
            max_file_bytes: 128 * 1024 * 1024,
            max_entries: 100_000,
        }
    }
}

/// Whether a path may appear inside a bundle.
///
/// Relative, forward slashes, at most 240 characters, no empty, `.` or `..` segment, no backslash,
/// no colon (a drive prefix or an alternate data stream on Windows) and no NUL.
pub fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 240
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains(':')
        && !path.contains('\0')
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// Reads a `.tar.zst` into path → bytes, refusing anything unsafe or over a limit.
pub fn unpack(archive: &[u8], limits: Limits) -> Result<BTreeMap<String, Vec<u8>>, RejectReason> {
    if archive.len() as u64 > limits.max_archive_bytes {
        return Err(RejectReason::TooLarge(format!(
            "the archive is {} bytes",
            archive.len()
        )));
    }
    let tar = decompress(archive, limits)?;
    read_tar(&tar, limits)
}

/// Decodes the zstd frame, refusing a decompression bomb before it is in memory.
fn decompress(archive: &[u8], limits: Limits) -> Result<Vec<u8>, RejectReason> {
    let decoder = ruzstd::decoding::StreamingDecoder::new(archive)
        .map_err(|error| RejectReason::ArchiveCorrupt(error.to_string()))?;
    let ceiling = limits.max_unpacked_bytes + TAR_OVERHEAD_ALLOWANCE;
    let mut tar = Vec::new();
    decoder
        .take(ceiling + 1)
        .read_to_end(&mut tar)
        .map_err(|error| RejectReason::ArchiveCorrupt(error.to_string()))?;
    if tar.len() as u64 > ceiling {
        return Err(RejectReason::TooLarge(
            "the archive decompresses to more than the limit".to_owned(),
        ));
    }
    Ok(tar)
}

/// Reads a ustar archive: regular files only, safe paths only, bounded.
fn read_tar(tar: &[u8], limits: Limits) -> Result<BTreeMap<String, Vec<u8>>, RejectReason> {
    let mut out: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut total = 0u64;
    let mut offset = 0usize;
    while offset + BLOCK <= tar.len() {
        let header = &tar[offset..offset + BLOCK];
        if header.iter().all(|byte| *byte == 0) {
            // The end-of-archive marker: two zero blocks, and anything after them is padding.
            break;
        }
        offset += BLOCK;
        let entry = Header::read(header)?;
        if entry.size > limits.max_file_bytes {
            return Err(RejectReason::TooLarge(entry.path));
        }
        let size =
            usize::try_from(entry.size).map_err(|_| RejectReason::TooLarge(entry.path.clone()))?;
        if offset + size > tar.len() {
            return Err(RejectReason::ArchiveCorrupt(format!(
                "{} is cut short",
                entry.path
            )));
        }
        let data = tar[offset..offset + size].to_vec();
        offset += size.next_multiple_of(BLOCK);

        // The same order as the knowledge base's own reader, so one hostile archive gets one name
        // in both repositories.
        if !safe_path(&entry.path) {
            return Err(RejectReason::UnsafePath(entry.path));
        }
        if !entry.is_regular {
            return Err(RejectReason::UnsafeEntry(entry.path));
        }
        total += entry.size;
        if total > limits.max_unpacked_bytes {
            return Err(RejectReason::TooLarge("the unpacked total".to_owned()));
        }
        if out.len() >= limits.max_entries {
            return Err(RejectReason::TooLarge("the entry count".to_owned()));
        }
        // A file system that ignores case would make two such paths one file, so the bundle is
        // refused everywhere rather than being a different bundle on Windows and on Linux.
        if out
            .keys()
            .any(|seen| seen.eq_ignore_ascii_case(&entry.path))
        {
            return Err(RejectReason::DuplicateEntry(entry.path));
        }
        out.insert(entry.path, data);
    }
    Ok(out)
}

/// What this reader takes from a 512-byte tar header.
struct Header {
    path: String,
    size: u64,
    is_regular: bool,
}

impl Header {
    fn read(block: &[u8]) -> Result<Self, RejectReason> {
        let name = field(block, 0, 100)?;
        let prefix = field(block, 345, 155)?;
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if path.is_empty() {
            return Err(RejectReason::UnsafePath("<empty>".to_owned()));
        }
        // A GNU long-name entry would make the path above a lie, so it is refused as an entry
        // that is not a regular file; the knowledge base's own path limit is 240 characters.
        let type_flag = block[156];
        let is_regular = type_flag == b'0' || type_flag == 0;
        let size = octal(block, 124, 12)
            .ok_or_else(|| RejectReason::ArchiveCorrupt(format!("{path} has no readable size")))?;
        Ok(Self {
            path,
            size,
            is_regular,
        })
    }
}

/// A NUL-terminated text field of a tar header.
fn field(block: &[u8], start: usize, len: usize) -> Result<String, RejectReason> {
    let raw = &block[start..start + len];
    let end = raw.iter().position(|byte| *byte == 0).unwrap_or(len);
    std::str::from_utf8(&raw[..end])
        .map(str::to_owned)
        .map_err(|_| RejectReason::UnsafePath("<not UTF-8>".to_owned()))
}

/// An octal number field of a tar header.
fn octal(block: &[u8], start: usize, len: usize) -> Option<u64> {
    let raw = &block[start..start + len];
    let end = raw
        .iter()
        .position(|byte| *byte == 0 || *byte == b' ')
        .unwrap_or(len);
    let text = std::str::from_utf8(&raw[..end]).ok()?.trim();
    if text.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(text, 8).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_a_path_that_could_leave_the_release() {
        for bad in [
            "../x", "/abs", "a/../b", "a//b", "C:/x", r"a\b", "./a", "", "a/", "a\0b",
        ] {
            assert!(!safe_path(bad), "{bad:?} must be refused");
        }
        for good in [
            "index/articles.json",
            "files/engines/example/proof/one-token.json",
            "a",
        ] {
            assert!(safe_path(good), "{good:?} must be accepted");
        }
        assert!(!safe_path(&"a".repeat(241)));
        assert!(safe_path(&"a".repeat(240)));
    }

    #[test]
    fn refuses_something_that_is_not_a_zstd_frame() {
        let error = unpack(b"not zstd at all", Limits::default()).unwrap_err();
        assert_eq!(error.code(), "ARCHIVE_CORRUPT");
    }

    #[test]
    fn refuses_an_archive_over_the_limit_before_decoding_it() {
        let limits = Limits {
            max_archive_bytes: 4,
            ..Limits::default()
        };
        let error = unpack(b"more than four bytes", limits).unwrap_err();
        assert_eq!(error.code(), "TOO_LARGE");
    }

    #[test]
    fn reads_an_octal_field_the_way_tar_writes_it() {
        let mut block = [0u8; BLOCK];
        block[124..136].copy_from_slice(b"00000000144\0");
        assert_eq!(octal(&block, 124, 12), Some(100));
        block[124..136].copy_from_slice(b"            ");
        assert_eq!(octal(&block, 124, 12), Some(0));
        block[124..136].copy_from_slice(b"not octal!!\0");
        assert_eq!(octal(&block, 124, 12), None);
    }
}
