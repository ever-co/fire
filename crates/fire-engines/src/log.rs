// SPDX-License-Identifier: Apache-2.0
//! What a program writes: captured, bounded, redacted and never trusted (spec F10, D-F10-22;
//! spec F04, D-F04-39).
//!
//! The output is read line by line as it arrives. Each line is cut at a bound, passed through
//! F01's redactor at its identity level, and written to one file. The file keeps the first
//! half and the last half of what it may hold; what lay between is dropped, and the file says
//! how much. Nothing here reads a line for its meaning.
//!
//! The first half is on disk as it arrives. The last half is held in memory, because which
//! lines are the last is known only at the end, and is written when the output ends.
//!
//! An engine's log is kept another way: everything is written as it arrives, into files that
//! rotate at a size, of which a number are kept. Beside it Fire keeps a log of its own, of
//! what it did to the instance and why.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use fire_state::{Redactor, Scrub};

/// What was captured of one program's output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Captured {
    /// Every byte the program wrote, kept or not.
    pub bytes: u64,
    /// Bytes of whole lines dropped from the middle, because the output was longer than the
    /// file may be. `0` is stated: nothing was dropped.
    pub dropped_bytes: u64,
    /// Lines that were longer than a line may be, and were cut.
    pub cut_lines: u64,
    /// Whether everything that was kept reached the file. `false`: a write failed, and the
    /// file holds less than this value says.
    pub written: bool,
}

/// Where the output goes.
pub(crate) enum Sink {
    /// One file holding the first and the last half of what it may: a `run` step's output.
    Bounded(Bounded),
    /// Files that rotate and lose nothing but the oldest: an engine's log.
    Rotating(Rotating),
}

impl Sink {
    pub(crate) fn bounded(file: File, keep: u64) -> Self {
        Self::Bounded(Bounded::new(file, keep))
    }

    pub(crate) fn rotating(path: PathBuf, file: File, rotate_bytes: u64, files: u32) -> Self {
        let size = file.metadata().map_or(0, |found| found.len());
        Self::Rotating(Rotating {
            path,
            file: Some(file),
            size,
            rotate_bytes,
            files,
            written: true,
        })
    }

    /// One redacted line, with its line end.
    fn line(&mut self, line: Vec<u8>) {
        match self {
            Self::Bounded(sink) => sink.line(line),
            Self::Rotating(sink) => sink.line(&line),
        }
    }

    /// Ends the capture. Returns how many bytes were dropped, and whether every write held.
    fn finish(self) -> (u64, bool) {
        match self {
            Self::Bounded(sink) => sink.finish(),
            Self::Rotating(mut sink) => {
                if let Some(file) = sink.file.as_mut()
                    && file.flush().is_err()
                {
                    sink.written = false;
                }
                (0, sink.written)
            }
        }
    }
}

/// A log that rotates (D-F10-22): when a line would take the file past its size, the file
/// becomes `<name>.1`, the one before it `<name>.2`, and so on, and the oldest is removed, so
/// that `files` files are kept in all.
pub(crate) struct Rotating {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    rotate_bytes: u64,
    files: u32,
    written: bool,
}

impl Rotating {
    fn numbered(&self, number: u32) -> PathBuf {
        let mut name = self.path.as_os_str().to_owned();
        name.push(format!(".{number}"));
        PathBuf::from(name)
    }

    fn rotate(&mut self) {
        // Closed before it is renamed: a file that is open cannot be renamed on every system.
        self.file = None;
        let oldest = self.files.saturating_sub(1);
        if oldest == 0 {
            let _ = std::fs::remove_file(&self.path);
        } else {
            let _ = std::fs::remove_file(self.numbered(oldest));
            for number in (1..oldest).rev() {
                let _ = std::fs::rename(self.numbered(number), self.numbered(number + 1));
            }
            let _ = std::fs::rename(&self.path, self.numbered(1));
        }
        self.file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .ok();
        self.size = 0;
    }

    fn line(&mut self, line: &[u8]) {
        let length = line.len() as u64;
        if self.size > 0 && self.size + length > self.rotate_bytes {
            self.rotate();
        }
        match self.file.as_mut().map(|file| file.write_all(line)) {
            Some(Ok(())) => self.size += length,
            _ => self.written = false,
        }
    }
}

/// Adds one line of Fire's own to a log beside an engine's: what Fire did to the instance,
/// and why (D-F10-22). Through the redactor, like everything else that is written there. A
/// line that cannot be written is not worth failing a start or a stop for.
pub(crate) fn note(path: &Path, redactor: &Redactor, text: &str) {
    let line = format!(
        "{} {}\n",
        fire_types::Timestamp::now(),
        redactor.redact_str(text, Scrub::SecretsAndIdentity)
    );
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = file.write_all(line.as_bytes());
    }
}

/// The end of a log, at most `bytes` of it: what a release's signals are matched against
/// (D-F10-17). It is read from the file, so it is what the redactor let through.
pub(crate) fn end_of(path: &Path, bytes: u64) -> String {
    use std::io::{Seek, SeekFrom};

    let Ok(mut file) = File::open(path) else {
        return String::new();
    };
    let length = file.metadata().map_or(0, |found| found.len());
    if file
        .seek(SeekFrom::Start(length.saturating_sub(bytes)))
        .is_err()
    {
        return String::new();
    }
    let mut end = Vec::new();
    let _ = file.take(bytes).read_to_end(&mut end);
    String::from_utf8_lossy(&end).into_owned()
}

/// One file holding the first and the last half of `keep` bytes.
pub(crate) struct Bounded {
    file: File,
    head_room: u64,
    tail_room: u64,
    head_open: bool,
    tail: VecDeque<Vec<u8>>,
    tail_bytes: u64,
    dropped: u64,
    written: bool,
}

impl Bounded {
    fn new(file: File, keep: u64) -> Self {
        Self {
            file,
            head_room: keep / 2,
            tail_room: keep - keep / 2,
            head_open: true,
            tail: VecDeque::new(),
            tail_bytes: 0,
            dropped: 0,
            written: true,
        }
    }

    fn write(&mut self, bytes: &[u8]) {
        if self.written && self.file.write_all(bytes).is_err() {
            self.written = false;
        }
    }

    /// One redacted line, with its line end.
    fn line(&mut self, line: Vec<u8>) {
        let length = line.len() as u64;
        if self.head_open && length <= self.head_room {
            self.head_room -= length;
            self.write(&line);
            return;
        }
        // The first line that does not fit closes the first half for good: a later, shorter
        // line written there would be out of order.
        self.head_open = false;
        self.tail_bytes += length;
        self.tail.push_back(line);
        while self.tail_bytes > self.tail_room {
            let Some(oldest) = self.tail.pop_front() else {
                break;
            };
            self.tail_bytes -= oldest.len() as u64;
            self.dropped += oldest.len() as u64;
        }
    }

    /// Writes what was held back and says what was dropped.
    fn finish(mut self) -> (u64, bool) {
        if self.dropped > 0 {
            let note = format!(
                "[fire] {} bytes of output were dropped here: only the first and the last part are kept\n",
                self.dropped
            );
            self.write(note.as_bytes());
        }
        for line in std::mem::take(&mut self.tail) {
            self.write(&line);
        }
        if self.file.flush().is_err() {
            self.written = false;
        }
        (self.dropped, self.written)
    }
}

/// Reads `from` to its end into `sink`. Returns when every holder of the other end is gone.
pub(crate) fn copy(
    mut from: impl Read,
    mut sink: Sink,
    redactor: &Redactor,
    line_bytes: usize,
) -> Captured {
    let mut bytes = 0_u64;
    let mut cut_lines = 0_u64;
    let mut line: Vec<u8> = Vec::new();
    let mut cut = false;
    let mut emit = |line: &mut Vec<u8>, cut: &mut bool, sink: &mut Sink| {
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        // Output is not trusted to be text: what is not is replaced, not passed on.
        let text = String::from_utf8_lossy(line);
        let mut redacted = redactor
            .redact_str(&text, Scrub::SecretsAndIdentity)
            .into_bytes();
        redacted.push(b'\n');
        sink.line(redacted);
        if *cut {
            cut_lines += 1;
        }
        line.clear();
        *cut = false;
    };

    let mut buffer = [0_u8; 8192];
    loop {
        // A read that fails is the other end going away: the output has ended either way.
        let read = match from.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        bytes += read as u64;
        for piece in buffer[..read].split_inclusive(|byte| *byte == b'\n') {
            let (content, ends) = match piece.split_last() {
                Some((b'\n', content)) => (content, true),
                _ => (piece, false),
            };
            let room = line_bytes.saturating_sub(line.len());
            let kept = content.len().min(room);
            line.extend_from_slice(&content[..kept]);
            cut |= kept < content.len();
            if ends {
                emit(&mut line, &mut cut, &mut sink);
            }
        }
    }
    if !line.is_empty() || cut {
        emit(&mut line, &mut cut, &mut sink);
    }
    let (dropped_bytes, written) = sink.finish();
    Captured {
        bytes,
        dropped_bytes,
        cut_lines,
        written,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Seek;

    use fire_state::RedactorConfig;

    use super::*;

    fn run(output: &[u8], keep: u64, line_bytes: usize) -> (Captured, String) {
        let mut file = tempfile::tempfile().unwrap();
        let sink = Sink::bounded(file.try_clone().unwrap(), keep);
        let redactor = Redactor::new(RedactorConfig {
            home: Some("/home/someone".to_owned()),
            ..RedactorConfig::default()
        });
        let captured = copy(output, sink, &redactor, line_bytes);
        let mut text = String::new();
        file.rewind().unwrap();
        file.read_to_string(&mut text).unwrap();
        (captured, text)
    }

    #[test]
    fn short_output_is_kept_whole() {
        let (captured, text) = run(b"one\r\ntwo\nthree", 1024, 100);
        assert_eq!(text, "one\ntwo\nthree\n");
        assert_eq!(
            captured,
            Captured {
                bytes: 14,
                dropped_bytes: 0,
                cut_lines: 0,
                written: true
            }
        );
    }

    #[test]
    fn output_above_the_cap_keeps_its_first_and_last_half_and_says_what_went() {
        let mut output = Vec::new();
        for line in 0..100 {
            output.extend_from_slice(format!("line {line:03}\n").as_bytes());
        }
        // Each line is nine bytes. Forty bytes are twenty at each end: two whole lines.
        let (captured, text) = run(&output, 40, 100);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(&lines[..2], ["line 000", "line 001"]);
        assert_eq!(&lines[lines.len() - 2..], ["line 098", "line 099"]);
        assert_eq!(captured.dropped_bytes, 9 * 96);
        assert!(lines[2].starts_with("[fire] 864 bytes of output were dropped here"));
        assert_eq!(lines.len(), 2 + 1 + 2);
        assert_eq!(captured.bytes, 900);
    }

    #[test]
    fn a_long_line_is_cut_and_counted() {
        let (captured, text) = run(b"0123456789abcdef\nshort\n", 1024, 10);
        assert_eq!(text, "0123456789\nshort\n");
        assert_eq!(captured.cut_lines, 1);
    }

    #[test]
    fn a_line_is_redacted_before_it_is_written() {
        let (_, text) = run(
            b"reading /home/someone/models with Authorization: Bearer abcdefghijklmnopqrstuvwxyz012345\n",
            1024,
            1024,
        );
        assert!(!text.contains("someone"), "{text}");
        assert!(!text.contains("abcdefghijklmnop"), "{text}");
    }

    /// Every kind of credential Fire holds, and a provider's key and a hub token, printed by a
    /// program, is removed from its log by its shape (spec F01, D-F01-53). Each is made here at
    /// run time, so no file of the repository holds one.
    #[test]
    fn every_kind_of_credential_is_removed_from_a_line() {
        let hex: String = "0123456789abcdef"
            .chars()
            .cycle()
            .skip(5)
            .take(64)
            .collect();
        let key: String = "Ab3dEf6hIj9kLm2nOp5qRs8tUv1wXy4z"
            .chars()
            .cycle()
            .take(40)
            .collect();
        let mut words = vec!["engine says:".to_owned()];
        words.extend(
            fire_state::redact::FIRE_TOKEN_PREFIXES
                .iter()
                .map(|prefix| format!("{prefix}{hex}")),
        );
        words.push(format!("sk-{key}"));
        words.push(format!("hf_{key}"));
        let printed = format!("{}\n", words.join(" "));
        let (_, text) = run(printed.as_bytes(), 4096, 4096);
        assert!(text.starts_with("engine says:"), "{text}");
        assert!(!text.contains(&hex), "{text}");
        assert!(!text.contains(&key), "{text}");
        assert_eq!(text.matches(fire_state::redact::MASK).count(), 7, "{text}");
    }

    #[test]
    fn bytes_that_are_not_text_do_not_stop_the_capture() {
        let (captured, text) = run(&[0xff, 0xfe, b'a', b'\n', b'b', b'\n'], 1024, 100);
        assert!(text.ends_with("a\nb\n"), "{text:?}");
        assert_eq!(captured.bytes, 6);
    }
}
