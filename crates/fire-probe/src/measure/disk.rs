// SPDX-License-Identifier: Apache-2.0
//! Read speed of the volume that holds the model store (spec F02, D-F02-24).
//!
//! Loading a model is a long sequential read, and a model that does not fit in memory is paged
//! from the file while it generates. Both are bounded by this number — but only if the page cache
//! is out of the way: a cached read measures memory, not the disk. So the file is reopened with
//! the cache bypassed where the operating system allows it, and where it does not, the result
//! says so and is recorded at low confidence.
//!
//! The measurement prefers a large file that is already on the volume. Only when there is none
//! does it write **one** temporary file, which a guard removes on every path out.

// A rate is a fraction of real numbers; counting bytes and seconds into one means a cast.
#![allow(clippy::cast_precision_loss)]

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The block size of the sequential read.
pub const BLOCK_BYTES: usize = 1024 * 1024;
/// The alignment an unbuffered read needs on Windows and Linux.
pub const ALIGNMENT: usize = 4096;
/// The temporary file's size, when one has to be written.
pub const TEMP_BYTES: u64 = 128 * 1024 * 1024;
/// How long each half of the measurement may take.
const BUDGET: Duration = Duration::from_millis(1_500);
/// The smallest file worth measuring on.
pub const MIN_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// What the measurement found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiskSpeed {
    /// Sequential read, megabytes per second.
    pub seq_mbps: f64,
    /// 4 KiB random reads per second.
    pub rand_4k_iops: f64,
    /// 64 KiB random reads, megabytes per second.
    pub rand_64k_mbps: f64,
    /// Whether the page cache was really out of the way. When it was not, the numbers describe
    /// memory as much as the disk.
    pub cache_bypassed: bool,
    /// How long the whole measurement took.
    pub duration: Duration,
}

/// Removes a file it created, whatever happens afterwards.
pub struct TempFile {
    path: PathBuf,
}

impl TempFile {
    /// Writes a file of [`TEMP_BYTES`] in `folder`, for the measurement to read back.
    pub fn create(folder: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(folder)?;
        let path = folder.join(format!("fire-probe-{}.tmp", std::process::id()));
        let guard = Self { path };
        let mut file = File::create(&guard.path)?;
        let block = vec![0x5au8; BLOCK_BYTES];
        let mut written = 0u64;
        while written < TEMP_BYTES {
            use std::io::Write as _;
            file.write_all(&block)?;
            written += BLOCK_BYTES as u64;
        }
        file.sync_all()?;
        Ok(guard)
    }

    /// Where the file is.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Opens a file with the page cache out of the way, where the operating system allows it.
///
/// Returns the file and whether the bypass really happened.
pub fn open_bypassed(path: &Path) -> io::Result<(File, bool)> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        // Unbuffered and sequential: the first flag is the bypass, the second tells the cache
        // manager not to keep what it does read.
        const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
        const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
        if let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_NO_BUFFERING | FILE_FLAG_SEQUENTIAL_SCAN)
            .open(path)
        {
            return Ok((file, true));
        }
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        if let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECT)
            .open(path)
        {
            return Ok((file, true));
        }
    }
    let file = OpenOptions::new().read(true).open(path)?;
    #[cfg(target_os = "macos")]
    {
        if crate::os::unix::no_cache(&file) {
            return Ok((file, true));
        }
    }
    Ok((file, false))
}

/// A buffer whose address is a multiple of [`ALIGNMENT`], which an unbuffered read needs.
struct Aligned {
    bytes: Vec<u8>,
    offset: usize,
    length: usize,
}

impl Aligned {
    fn new(length: usize) -> Self {
        let bytes = vec![0u8; length + ALIGNMENT];
        let offset = ALIGNMENT - (bytes.as_ptr() as usize % ALIGNMENT);
        let offset = if offset == ALIGNMENT { 0 } else { offset };
        Self {
            bytes,
            offset,
            length,
        }
    }

    fn slice(&mut self) -> &mut [u8] {
        &mut self.bytes[self.offset..self.offset + self.length]
    }
}

/// Reads at an offset without moving the file's own position.
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt as _;
        file.seek_read(buffer, offset)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt as _;
        file.read_at(buffer, offset)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (file, buffer, offset);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no positional read on this platform",
        ))
    }
}

/// Measures sequential and random reads of `path`.
pub fn measure(path: &Path, file_size_bytes: u64) -> Option<DiskSpeed> {
    let started = Instant::now();
    let (file, cache_bypassed) = open_bypassed(path).ok()?;
    let usable = file_size_bytes.min(2 * 1024 * 1024 * 1024);
    if usable < MIN_FILE_BYTES {
        return None;
    }

    // Sequential: whole blocks from the start, until the budget runs out.
    let mut buffer = Aligned::new(BLOCK_BYTES);
    let mut read_bytes: u64 = 0;
    let sequential_started = Instant::now();
    let mut offset = 0u64;
    while offset + BLOCK_BYTES as u64 <= usable && sequential_started.elapsed() < BUDGET {
        match read_at(&file, buffer.slice(), offset) {
            Ok(0) | Err(_) => break,
            Ok(count) => read_bytes += count as u64,
        }
        offset += BLOCK_BYTES as u64;
    }
    let sequential = sequential_started.elapsed().as_secs_f64();
    if read_bytes == 0 || sequential <= 0.0 {
        return None;
    }
    let seq_mbps = read_bytes as f64 / sequential / 1_000_000.0;

    // Random: aligned offsets drawn from a sequence that does not repeat for a long time.
    let (rand_4k_iops, _) = random_pass(&file, usable, 4 * 1024);
    let (_, rand_64k_mbps) = random_pass(&file, usable, 64 * 1024);

    Some(DiskSpeed {
        seq_mbps,
        rand_4k_iops,
        rand_64k_mbps,
        cache_bypassed,
        duration: started.elapsed(),
    })
}

/// One pass of random reads of `size` bytes, returning reads per second and megabytes per second.
fn random_pass(file: &File, usable: u64, size: usize) -> (f64, f64) {
    let blocks = (usable / size as u64).max(1);
    let mut buffer = Aligned::new(size);
    let mut position = 1u64;
    let mut reads = 0u64;
    let started = Instant::now();
    while started.elapsed() < BUDGET / 2 {
        // A multiplicative step over the block count: spread out, repeatable, and no dependency
        // on a random-number generator.
        position = position
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let block = position % blocks;
        let offset = block * size as u64;
        match read_at(file, buffer.slice(), offset) {
            Ok(0) | Err(_) => break,
            Ok(_) => reads += 1,
        }
        if reads > 200_000 {
            break;
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    if reads == 0 || elapsed <= 0.0 {
        return (0.0, 0.0);
    }
    let iops = reads as f64 / elapsed;
    (iops, iops * size as f64 / 1_000_000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_aligned_buffer_starts_on_a_sector_boundary() {
        for length in [4096usize, 64 * 1024, BLOCK_BYTES] {
            let mut buffer = Aligned::new(length);
            let slice = buffer.slice();
            assert_eq!(slice.len(), length);
            assert_eq!(slice.as_ptr() as usize % ALIGNMENT, 0);
        }
    }

    #[test]
    fn the_temporary_file_is_written_and_then_removed() {
        let folder = tempfile::tempdir().unwrap();
        let path = {
            let temp = TempFile::create(folder.path()).unwrap();
            let path = temp.path().to_path_buf();
            assert!(path.is_file());
            assert_eq!(std::fs::metadata(&path).unwrap().len(), TEMP_BYTES);
            path
        };
        assert!(!path.exists(), "the guard must remove the file");
    }

    #[test]
    fn a_file_too_small_to_measure_is_refused_rather_than_guessed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("small");
        std::fs::write(&path, vec![0u8; 1024]).unwrap();
        assert!(measure(&path, 1024).is_none());
    }

    #[test]
    fn this_machine_measures_its_own_temporary_file() {
        let folder = tempfile::tempdir().unwrap();
        let temp = TempFile::create(folder.path()).unwrap();
        let speed = measure(temp.path(), TEMP_BYTES).expect("a file just written can be read");
        assert!(speed.seq_mbps > 0.0, "{} MB/s", speed.seq_mbps);
        assert!(speed.rand_4k_iops > 0.0);
        assert!(speed.duration < Duration::from_secs(12));
    }
}
