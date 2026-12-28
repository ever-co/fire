// SPDX-License-Identifier: Apache-2.0
//! A zip archive's directory, read by Fire itself (spec F04, D-F04-32 and D-F04-50).
//!
//! An archive is unpacked only after its bytes were compared with the pin of the signed
//! release, so what is read here is the reviewed artifact and not something a stranger sent.
//! It is read strictly all the same: the directory at the end of the file is the one account
//! of what the archive holds, every entry's bytes are checked against the length and the
//! checksum that directory states, and anything this reader does not know — the 64-bit form,
//! an archive in several parts, an encrypted entry, a compression other than "stored" and
//! "deflate" — is refused rather than guessed at.
//!
//! The numbers in this file are the format's own: the sizes and offsets of its three fixed
//! records. None of them is a decision.

use std::io::{Read, Seek, SeekFrom};

/// The signature of the record that ends the archive.
const END: u32 = 0x0605_4b50;
/// The signature of one entry of the directory.
const CENTRAL: u32 = 0x0201_4b50;
/// The signature of the record before an entry's bytes.
const LOCAL: u32 = 0x0403_4b50;

/// The fixed part of the ending record, of a directory entry, and of a local record.
const END_BYTES: usize = 22;
const CENTRAL_BYTES: usize = 46;
const LOCAL_BYTES: usize = 30;
/// The longest comment that may follow the ending record.
const COMMENT_BYTES: usize = 65_535;

/// The value a field holds when the real one is in the 64-bit form's own records.
const WIDE_16: u16 = 0xffff;
const WIDE_32: u32 = 0xffff_ffff;

/// The systems that state a file's mode in an entry.
const MADE_ON_UNIX: [u8; 2] = [3, 19];

/// "Stored": the bytes as they are.
const STORED: u16 = 0;
/// "Deflate".
const DEFLATE: u16 = 8;

/// One entry of the directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ZipEntry {
    /// The entry's name, as the archive spells it. A folder's ends in `/`.
    pub(crate) name: String,
    /// The file's mode, when the archive was made on a system that has one. Absent: the
    /// archive states none.
    pub(crate) mode: Option<u32>,
    /// Whether the entry is encrypted.
    pub(crate) encrypted: bool,
    /// How the bytes are stored.
    method: u16,
    /// The checksum of the bytes once they are unpacked.
    pub(crate) crc32: u32,
    /// How many bytes the entry takes in the archive.
    compressed: u64,
    /// How many bytes it unpacks to.
    pub(crate) size: u64,
    /// Where its local record begins.
    offset: u64,
}

impl ZipEntry {
    /// Whether this build reads the way the entry's bytes are stored.
    pub(crate) const fn is_readable(&self) -> bool {
        matches!(self.method, STORED | DEFLATE)
    }
}

fn short(bytes: &[u8], at: usize) -> u16 {
    bytes
        .get(at..at + 2)
        .map_or(0, |found| u16::from_le_bytes([found[0], found[1]]))
}

fn long(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).map_or(0, |found| {
        u32::from_le_bytes([found[0], found[1], found[2], found[3]])
    })
}

/// Reads the directory of an archive: every entry, in the archive's order. `most` is how many
/// entries the archive may hold; one more is refused before anything is read of it.
pub(crate) fn directory<R: Read + Seek>(file: &mut R, most: u64) -> Result<Vec<ZipEntry>, String> {
    let unreadable = |_| "the archive's directory could not be read".to_owned();
    let length = file.seek(SeekFrom::End(0)).map_err(unreadable)?;
    let tail_bytes = usize::try_from(length)
        .unwrap_or(usize::MAX)
        .min(END_BYTES + COMMENT_BYTES);
    if tail_bytes < END_BYTES {
        return Err("the file is too short to be a zip archive".to_owned());
    }
    let mut tail = vec![0_u8; tail_bytes];
    file.seek(SeekFrom::Start(length - tail_bytes as u64))
        .map_err(unreadable)?;
    file.read_exact(&mut tail).map_err(unreadable)?;
    // The ending record is the last one whose comment runs exactly to the end of the file.
    let end = (0..=tail_bytes - END_BYTES)
        .rev()
        .find(|at| {
            long(&tail, *at) == END
                && usize::from(short(&tail, at + 20)) == tail_bytes - at - END_BYTES
        })
        .ok_or("the file does not end as a zip archive does")?;
    let record = &tail[end..];
    if short(record, 4) != 0 || short(record, 6) != 0 || short(record, 8) != short(record, 10) {
        return Err("an archive in several parts is not read".to_owned());
    }
    let (count, bytes, offset) = (short(record, 10), long(record, 12), long(record, 16));
    if count == WIDE_16 || bytes == WIDE_32 || offset == WIDE_32 {
        return Err("an archive of the 64-bit form is not read".to_owned());
    }
    if u64::from(count) > most {
        return Err("the archive holds more entries than it may".to_owned());
    }
    if u64::from(offset) + u64::from(bytes) > length {
        return Err("the archive's directory lies outside the file".to_owned());
    }
    let mut central = vec![0_u8; bytes as usize];
    file.seek(SeekFrom::Start(u64::from(offset)))
        .map_err(unreadable)?;
    file.read_exact(&mut central).map_err(unreadable)?;

    let mut entries = Vec::with_capacity(usize::from(count));
    let mut at = 0;
    for _ in 0..count {
        let fixed = central
            .get(at..at + CENTRAL_BYTES)
            .filter(|fixed| long(fixed, 0) == CENTRAL)
            .ok_or("the archive's directory is damaged")?;
        let (name, extra, comment) = (
            usize::from(short(fixed, 28)),
            usize::from(short(fixed, 30)),
            usize::from(short(fixed, 32)),
        );
        let spelled = central
            .get(at + CENTRAL_BYTES..at + CENTRAL_BYTES + name)
            .ok_or("the archive's directory is damaged")?;
        let (compressed, size, local) = (long(fixed, 20), long(fixed, 24), long(fixed, 42));
        if compressed == WIDE_32 || size == WIDE_32 || local == WIDE_32 {
            return Err("an archive of the 64-bit form is not read".to_owned());
        }
        let made_on = fixed[5];
        entries.push(ZipEntry {
            name: String::from_utf8(spelled.to_vec())
                .map_err(|_| "the archive holds a name that is not text")?,
            mode: MADE_ON_UNIX
                .contains(&made_on)
                .then(|| long(fixed, 38) >> 16),
            encrypted: short(fixed, 8) & 1 == 1,
            method: short(fixed, 10),
            crc32: long(fixed, 16),
            compressed: u64::from(compressed),
            size: u64::from(size),
            offset: u64::from(local),
        });
        at += CENTRAL_BYTES + name + extra + comment;
    }
    Ok(entries)
}

/// The unpacked bytes of one entry, as a reader. What it yields must still be counted and
/// checked against the entry's size and checksum by whoever reads it.
pub(crate) fn open<'r, R: Read + Seek>(
    file: &'r mut R,
    entry: &ZipEntry,
) -> Result<Box<dyn Read + 'r>, String> {
    let damaged = |_| "an entry's record could not be read".to_owned();
    let mut fixed = [0_u8; LOCAL_BYTES];
    file.seek(SeekFrom::Start(entry.offset)).map_err(damaged)?;
    file.read_exact(&mut fixed).map_err(damaged)?;
    if long(&fixed, 0) != LOCAL {
        return Err("an entry is not where the archive's directory says it is".to_owned());
    }
    let skip = u64::from(short(&fixed, 26)) + u64::from(short(&fixed, 28));
    file.seek(SeekFrom::Current(i64::try_from(skip).unwrap_or(0)))
        .map_err(damaged)?;
    let stored = file.take(entry.compressed);
    match entry.method {
        STORED => Ok(Box::new(stored)),
        DEFLATE => Ok(Box::new(flate2::read::DeflateDecoder::new(stored))),
        _ => Err("an entry is compressed in a way this build does not read".to_owned()),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn a_file_that_is_no_archive_is_refused_and_never_guessed_at() {
        for bytes in [
            Vec::new(),
            vec![0_u8; 10],
            vec![0_u8; 4096],
            b"PK\x03\x04 not really".to_vec(),
        ] {
            assert!(directory(&mut Cursor::new(bytes), 10).is_err());
        }
        // An ending record that claims a directory outside the file.
        let mut end = vec![0_u8; END_BYTES];
        end[..4].copy_from_slice(&END.to_le_bytes());
        end[12..16].copy_from_slice(&100_u32.to_le_bytes());
        assert!(directory(&mut Cursor::new(end.clone()), 10).is_err());
        // The 64-bit form, said by its marker.
        end[12..16].copy_from_slice(&WIDE_32.to_le_bytes());
        let refused = directory(&mut Cursor::new(end), 10).unwrap_err();
        assert!(refused.contains("64-bit"), "{refused}");
        // An empty archive is an archive.
        let mut empty = vec![0_u8; END_BYTES];
        empty[..4].copy_from_slice(&END.to_le_bytes());
        assert_eq!(directory(&mut Cursor::new(empty), 10), Ok(Vec::new()));
    }
}
