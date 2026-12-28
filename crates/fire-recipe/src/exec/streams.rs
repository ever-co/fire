// SPDX-License-Identifier: Apache-2.0
//! The decoders under the tar layer of an unpack (spec F04, D-F04-32 and D-F04-90).
//!
//! A `tar.gz` is one gzip stream, a `tar.zst` one or more zstd frames, a `tar.xz` one or more
//! xz streams. Each decoder here gives the tar layer the bytes of the whole file, frame after
//! frame, and refuses — as an error of its own kind, which the unpack turns into its refusal —
//! a file that ends in the middle of a frame, bytes after the last frame that are not one, a
//! frame whose own checksum does not hold, and a frame that asks for more memory than
//! [`Limits::unpack_window_bytes`](crate::effects::Limits) allows. That last one is refused
//! before anything is set aside for it.
//!
//! The pin's SHA-256 over the whole file was compared before any of this is read, so a
//! decoder's own check adds nothing to what the file is; it says that the decoder read it
//! the way it was written.

use std::io::{self, BufRead, BufReader, Read};

use ruzstd::decoding::FrameDecoder;
use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};

/// The error kind a decoder answers with when a frame asks for more memory than it may have.
/// The unpack reads the kind, so the reason survives the tar layer, which keeps an error's
/// kind when it wraps it.
pub(crate) const TOO_LARGE: io::ErrorKind = io::ErrorKind::OutOfMemory;

/// Every zstd frame of a file in turn, skippable frames skipped.
pub(crate) struct ZstdFrames<R: Read> {
    source: BufReader<R>,
    decoder: FrameDecoder,
    /// Whether a frame is being decoded. `false` between two frames, and at the start.
    inside: bool,
    /// Whether the first frame has begun: a file with none is not an archive.
    began: bool,
}

impl<R: Read> ZstdFrames<R> {
    /// A reader of `source`'s frames, each allowed a window of at most `window` bytes.
    pub(crate) fn new(source: R, window: u64) -> Self {
        let mut decoder = FrameDecoder::new();
        decoder.set_max_window_size(window);
        Self {
            source: BufReader::new(source),
            decoder,
            inside: false,
            began: false,
        }
    }

    /// Begins the next frame. `false`: the file ended where a frame could begin, and that is
    /// its end.
    fn next_frame(&mut self) -> io::Result<bool> {
        loop {
            if self.source.fill_buf()?.is_empty() {
                if self.began {
                    return Ok(false);
                }
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the file holds no frame",
                ));
            }
            match self.decoder.init(&mut self.source) {
                Ok(()) => {
                    self.began = true;
                    self.inside = true;
                    return Ok(true);
                }
                Err(FrameDecoderError::ReadFrameHeaderError(ReadFrameHeaderError::SkipFrame {
                    length,
                    ..
                })) => {
                    // A frame that holds no content of the archive: its bytes are passed over,
                    // and all of them must be there.
                    let wanted = u64::from(length);
                    let skipped = io::copy(&mut (&mut self.source).take(wanted), &mut io::sink())?;
                    if skipped != wanted {
                        return Err(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "the file ends in the middle of a frame",
                        ));
                    }
                    self.began = true;
                }
                Err(FrameDecoderError::WindowSizeTooBig { .. }) => {
                    return Err(io::Error::new(
                        TOO_LARGE,
                        "a frame asks for a larger window than Fire decodes with",
                    ));
                }
                Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidData, error)),
            }
        }
    }
}

impl<R: Read> Read for ZstdFrames<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if !self.inside && !self.next_frame()? {
                return Ok(0);
            }
            if self.decoder.can_collect() > 0 {
                return self.decoder.read(buf);
            }
            if self.decoder.is_finished() {
                // A frame that carries a checksum of its content is held to it.
                if let (Some(stated), Some(computed)) = (
                    self.decoder.get_checksum_from_data(),
                    self.decoder.get_calculated_checksum(),
                ) && stated != computed
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "a frame's checksum does not hold",
                    ));
                }
                self.inside = false;
                continue;
            }
            // A frame cut short and a frame that is not one are both bytes the format does not
            // allow; the decoder does not tell the two apart, and the unpack need not.
            self.decoder
                .decode_blocks(
                    &mut self.source,
                    ruzstd::decoding::BlockDecodingStrategy::UptoBlocks(1),
                )
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        }
    }
}

/// Every xz stream of a file in turn, with the padding between them, each block's dictionary
/// bounded by `window` bytes.
pub(crate) fn xz_streams<R: Read>(source: R, window: u64) -> impl Read {
    // The decoder's bound is in KiB and covers the dictionary and its own working memory; a
    // bound past what it can say is the largest it can.
    let kib = u32::try_from(window / 1024).unwrap_or(u32::MAX);
    XzStreams(lzma_rust2::XzReader::new_mem_limit(source, true, kib))
}

/// The xz decoder, with its answer to a dictionary past its bound given the kind
/// [`TOO_LARGE`] on every system.
struct XzStreams<R: Read>(lzma_rust2::XzReader<R>);

impl<R: Read> Read for XzStreams<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf).map_err(|error| match error.kind() {
            io::ErrorKind::OutOfMemory => io::Error::new(
                TOO_LARGE,
                "a block asks for a larger dictionary than Fire decodes with",
            ),
            io::ErrorKind::UnexpectedEof => error,
            _ => io::Error::new(io::ErrorKind::InvalidData, error),
        })
    }
}
