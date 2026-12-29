// SPDX-License-Identifier: Apache-2.0
//! Bounded 7z input (D-F04-179). The decoder reads bytes. Only `Unpacker` writes paths.

use std::io::{self, Read};
use std::path::Path;

use fire_types::ActionCode;
use sevenz_rust2::{
    ArchiveEntry, ArchiveReader, Block, EncoderMethod as Method, EntryDecision, Password,
};

use super::{FOLDER, KIND, REGULAR, Refusal, Stated, Unpacker, zip_program};
use crate::effects::Limits;

/// A single data stream, optionally with one branch filter (no multi-stream transforms).
fn supported(block: &Block) -> bool {
    let mut compression = false;
    let mut branch = false;
    for coder in &block.coders {
        if coder.num_in_streams() != 1 || coder.num_out_streams() != 1 {
            return false;
        }
        match coder.encoder_method_id() {
            Method::ID_COPY | Method::ID_LZMA | Method::ID_LZMA2 if !compression => {
                compression = true;
            }
            Method::ID_BCJ_X86 | Method::ID_BCJ_ARM64 if !branch => branch = true,
            _ => return false,
        }
    }
    compression
}

/// The low word holds Windows attributes. Unix writers put the mode in the high word.
fn mode(index: u64, entry: &ArchiveEntry) -> Result<Option<u32>, Refusal> {
    const DEVICE: u32 = 0x0040;
    const REPARSE: u32 = 0x0400;
    const DIRECTORY: u32 = 0x0010;
    let flags = if entry.has_windows_attributes {
        entry.windows_attributes
    } else {
        0
    };
    let mode = flags >> u16::BITS;
    let kind = mode & KIND;
    if entry.is_anti_item
        || flags & (DEVICE | REPARSE) != 0
        || (kind != 0 && kind != if entry.is_directory { FOLDER } else { REGULAR })
        || (entry.is_directory && (entry.has_stream || entry.size != 0))
        || (!entry.is_directory && (flags & DIRECTORY != 0 || entry.name.ends_with('/')))
    {
        return Err(Refusal::entry(
            index,
            "an entry other than a regular file or folder",
        ));
    }
    Ok((mode != 0).then_some(mode))
}

/// Keep decoder errors distinct from errors of the destination volume. Never journal a
/// decoder message, which might contain names taken from the input.
struct Data<'a>(&'a mut dyn Read);

impl Read for Data<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0
            .read(buf)
            .map_err(|_| io::ErrorKind::InvalidData.into())
    }
}

fn write_entry(
    unpacker: &mut Unpacker<'_>,
    index: u64,
    entry: &ArchiveEntry,
    stream: &mut dyn Read,
) -> Result<(), Refusal> {
    let mode = mode(index, entry)?;
    let Some(path) = unpacker.admit(index, &entry.name, entry.is_directory)? else {
        return if entry.is_directory {
            Ok(())
        } else {
            Err(Refusal::entry(index, "a file without a name"))
        };
    };
    if entry.is_directory {
        return unpacker.folder(index, &path);
    }
    let crc32 = if entry.has_crc {
        Some(u32::try_from(entry.crc).map_err(|_| Refusal::entry(index, "an invalid checksum"))?)
    } else {
        None
    };
    let stated = Stated {
        size: entry.size,
        crc32,
    };
    let executable = zip_program(&path, mode, cfg!(windows));
    unpacker.file(index, &path, executable, &mut Data(stream), Some(&stated))
}

pub(super) fn unpack(
    path: &Path,
    limits: &Limits,
    unpacker: &mut Unpacker<'_>,
) -> Result<(), Refusal> {
    let invalid = || {
        Refusal::new(
            ActionCode::UnpackRefused,
            "the 7z archive could not be read",
        )
    };
    let file = std::fs::File::open(path)
        .map_err(|error| Refusal::new(ActionCode::WriteFailed, error.kind().to_string()))?;
    let kib = usize::try_from(limits.unpack_window_bytes / 1024).unwrap_or(usize::MAX);
    let mut reader = ArchiveReader::new_with_memory_limit(file, Password::empty(), kib)
        .map_err(|_| invalid())?;
    reader.set_thread_count(1);
    let archive = reader.archive();
    let count = u64::try_from(archive.files.len()).map_err(|_| invalid())?;
    if count > unpacker.entries {
        return Err(Refusal::entry(
            unpacker.entries + 1,
            "more entries than the archive may hold",
        ));
    }
    if !archive.blocks.iter().all(supported) {
        return Err(Refusal::new(
            ActionCode::UnpackRefused,
            "an unsupported 7z method",
        ));
    }
    let mut room = unpacker.room;
    for (entry, index) in archive.files.iter().zip(1_u64..) {
        room = room
            .checked_sub(entry.size)
            .ok_or_else(|| Refusal::entry(index, "more bytes than the archive may unpack to"))?;
    }
    // A solid block shares a dictionary across files. Always consume it in decoder order,
    // including the final integrity check. Stop the entire archive on the first refusal.
    let mut seen = 0;
    let mut refusal = None;
    reader
        .for_each_entries_with_decision(|entry, bytes| {
            seen += 1;
            match write_entry(unpacker, seen, entry, bytes) {
                Ok(()) => Ok(EntryDecision::Continue),
                Err(error) => {
                    refusal = Some(error);
                    Ok(EntryDecision::Stop)
                }
            }
        })
        .map_err(|_| invalid())?;
    if let Some(error) = refusal {
        return Err(error);
    }
    if seen != count || unpacker.room != room {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_zip_accepts_a_regular_mode_and_refuses_special_records() {
        let mut entry = ArchiveEntry::new_file("sample");
        entry.has_windows_attributes = true;
        entry.windows_attributes = 0o100_755 << u16::BITS;
        assert_eq!(mode(1, &entry), Ok(Some(0o100_755)));
        for flags in [
            0x0400,                 // reparse point
            0x0040,                 // device
            0x0010,                 // directory flag on a file
            0o120_777 << u16::BITS, // Unix symbolic link
            0o020_600 << u16::BITS, // character device
        ] {
            entry.windows_attributes = flags;
            assert!(mode(1, &entry).is_err());
        }
        entry.windows_attributes = 0;
        entry.is_anti_item = true;
        assert!(mode(1, &entry).is_err());
    }
}
