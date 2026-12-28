// SPDX-License-Identifier: Apache-2.0
//! The media helpers (spec F11, D-F11-46, D-F11-95 … D-F11-97): a file part converted in the
//! request, in safe code, inside bounds.
//!
//! - `audio_to_wav_16k` reads WAV (integer or float samples), FLAC, MP3 and Ogg Vorbis, and
//!   writes WAV at 16 kHz, one channel, 16-bit samples.
//! - `image_to_png` reads PNG, JPEG, WebP, GIF (its first frame) and BMP, and writes PNG with 8
//!   bits per channel and alpha.
//!
//! A file is data. Its length or size is read from its own header and judged before a sample
//! is made; a header that lies is cut at the bound with the same answer; the conversion has a
//! deadline; and a decoder that fails or panics on a hostile file is `MEDIA_NOT_DECODABLE` — the
//! panic is caught here, and the server goes on. Memory that cannot be had is no panic, so a
//! decoder is never given a length it would make room for before looking (D-F11-121). This is the
//! one module that names a decoder.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use fire_types::endpoint::RefusalReason;
use fire_types::service::MediaHelper;
use lewton::samples::Samples as _;

use crate::vorbis_setup;

/// The rate a converted recording is written at.
const RATE: u32 = 16_000;
/// How many samples are read, or made, between two looks at the deadline.
const CHUNK: usize = 1 << 14;

/// The bounds a conversion keeps (spec F11, D-F11-59).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MediaBounds {
    /// The longest recording, in seconds.
    pub(crate) audio_seconds: u64,
    /// The most pixels of an image.
    pub(crate) image_pixels: u64,
    /// How long a conversion may take.
    pub(crate) deadline: Duration,
}

/// A converted file: its media type, a file name for its part, and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Converted {
    /// The media type.
    pub(crate) content_type: &'static str,
    /// The bytes.
    pub(crate) bytes: Vec<u8>,
}

/// Converts `file` as `helper` says, inside `bounds`.
pub(crate) fn convert(
    helper: MediaHelper,
    file: &[u8],
    bounds: MediaBounds,
) -> Result<Converted, RefusalReason> {
    let began = Instant::now();
    guarded(|| match helper {
        MediaHelper::AudioToWav16k => {
            audio_to_wav_16k(file, bounds, began).map(|bytes| Converted {
                content_type: "audio/wav",
                bytes,
            })
        }
        MediaHelper::ImageToPng => image_to_png(file, bounds, began).map(|bytes| Converted {
            content_type: "image/png",
            bytes,
        }),
    })
}

/// Runs a conversion. A decoder that panics on a hostile file is a file that cannot be decoded,
/// and nothing more: the panic is caught here, the request is answered, and the server goes on.
fn guarded(
    conversion: impl FnOnce() -> Result<Converted, RefusalReason>,
) -> Result<Converted, RefusalReason> {
    catch_unwind(AssertUnwindSafe(conversion)).unwrap_or(Err(RefusalReason::MediaNotDecodable))
}

// ── audio ────────────────────────────────────────────────────────────────────

/// What a recording is, by its own first bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Audio {
    Wav,
    Flac,
    Mp3,
    Vorbis,
}

/// The format of `file`. `MEDIA_FORMAT_NOT_SUPPORTED`: one with no decoder here — AAC, an MP4
/// or M4A container, Opus — or one that is not a recording at all.
fn audio_format(file: &[u8]) -> Result<Audio, RefusalReason> {
    let not_supported = RefusalReason::MediaFormatNotSupported;
    if file.len() >= 12 && &file[..4] == b"RIFF" && &file[8..12] == b"WAVE" {
        return Ok(Audio::Wav);
    }
    if file.starts_with(b"fLaC") {
        return Ok(Audio::Flac);
    }
    if file.starts_with(b"OggS") {
        // The first page holds the first header: Vorbis's, or another codec's (Opus).
        let first = &file[..file.len().min(512)];
        let vorbis = first.windows(7).any(|window| window == b"\x01vorbis");
        return if vorbis {
            Ok(Audio::Vorbis)
        } else {
            Err(not_supported)
        };
    }
    if file.starts_with(b"ID3") {
        return Ok(Audio::Mp3);
    }
    if let [0xFF, second, ..] = file {
        // A frame's sync: MPEG audio has a layer, AAC's ADTS has none.
        if second & 0xE0 == 0xE0 {
            return if second & 0x06 == 0 {
                Err(not_supported)
            } else {
                Ok(Audio::Mp3)
            };
        }
    }
    Err(not_supported)
}

/// A recording on its way to one channel at 16 kHz. Each sample is mixed and resampled as it is
/// read, so what is held is the result and a few samples of the source, whatever rate and however
/// many channels the file states (D-F11-122).
struct Recording {
    channels: u16,
    /// The most samples, all channels together, the recording may hold.
    most: u64,
    taken: u64,
    /// The sum of the frame's samples so far, and how many it has.
    frame: f32,
    in_frame: u16,
    resampler: Resampler,
    clock: Clock,
}

impl Recording {
    fn new(
        rate: u32,
        channels: u16,
        bounds: MediaBounds,
        clock: Clock,
    ) -> Result<Self, RefusalReason> {
        if rate == 0 || channels == 0 {
            return Err(RefusalReason::MediaNotDecodable);
        }
        let most = bounds
            .audio_seconds
            .saturating_mul(u64::from(rate))
            .saturating_mul(u64::from(channels));
        Ok(Self {
            channels,
            most,
            taken: 0,
            frame: 0.0,
            in_frame: 0,
            resampler: Resampler::new(rate, RATE),
            clock,
        })
    }

    /// Takes the next sample, or says why not: past the bound of length, or past the deadline.
    fn take(&mut self, sample: f32) -> Result<(), RefusalReason> {
        if self.taken >= self.most {
            return Err(RefusalReason::MediaTooLarge);
        }
        if self.taken.is_multiple_of(CHUNK as u64) {
            self.clock.check()?;
        }
        self.taken += 1;
        self.frame += sample;
        self.in_frame += 1;
        if self.in_frame == self.channels {
            self.end_frame()?;
        }
        Ok(())
    }

    /// The channels of the frame mixed into one, each at the same weight.
    fn end_frame(&mut self) -> Result<(), RefusalReason> {
        let mixed = self.frame * (1.0 / f32::from(self.channels));
        self.frame = 0.0;
        self.in_frame = 0;
        self.resampler.take(mixed, self.clock)
    }

    /// The recording as a WAV at 16 kHz, one channel, 16 bits. A file without a sample is none.
    fn finish(mut self) -> Result<Vec<u8>, RefusalReason> {
        if self.taken == 0 {
            return Err(RefusalReason::MediaNotDecodable);
        }
        if self.in_frame > 0 {
            self.end_frame()?;
        }
        Ok(wav_16(&self.resampler.finish(self.clock)?))
    }
}

/// When a conversion began, and how long it may take.
#[derive(Debug, Clone, Copy)]
struct Clock {
    began: Instant,
    deadline: Duration,
}

impl Clock {
    fn check(self) -> Result<(), RefusalReason> {
        if self.began.elapsed() >= self.deadline {
            return Err(RefusalReason::MediaTooLarge);
        }
        Ok(())
    }
}

fn audio_to_wav_16k(
    file: &[u8],
    bounds: MediaBounds,
    began: Instant,
) -> Result<Vec<u8>, RefusalReason> {
    let clock = Clock {
        began,
        deadline: bounds.deadline,
    };
    let recording = match audio_format(file)? {
        Audio::Wav => wav(file, bounds, clock)?,
        Audio::Flac => flac(file, bounds, clock)?,
        Audio::Mp3 => mp3(file, bounds, clock)?,
        Audio::Vorbis => vorbis(file, bounds, clock)?,
    };
    recording.finish()
}

fn wav(file: &[u8], bounds: MediaBounds, clock: Clock) -> Result<Recording, RefusalReason> {
    let not_decodable = |_| RefusalReason::MediaNotDecodable;
    let mut reader = hound::WavReader::new(Cursor::new(file)).map_err(not_decodable)?;
    let spec = reader.spec();
    let channels = spec.channels;
    // The length the header states, judged before a sample is made.
    if u64::from(reader.duration())
        > bounds
            .audio_seconds
            .saturating_mul(u64::from(spec.sample_rate))
    {
        return Err(RefusalReason::MediaTooLarge);
    }
    let mut recording = Recording::new(spec.sample_rate, channels, bounds, clock)?;
    match spec.sample_format {
        hound::SampleFormat::Float => {
            for sample in reader.samples::<f32>() {
                recording.take(sample.map_err(not_decodable)?)?;
            }
        }
        hound::SampleFormat::Int => {
            let scale = full_scale(spec.bits_per_sample)?;
            for sample in reader.samples::<i32>() {
                #[allow(clippy::cast_precision_loss)]
                let value = sample.map_err(not_decodable)? as f32 / scale;
                recording.take(value)?;
            }
        }
    }
    Ok(recording)
}

/// The value of a full-scale sample of `bits` bits.
fn full_scale(bits: u16) -> Result<f32, RefusalReason> {
    if !(1..=32).contains(&bits) {
        return Err(RefusalReason::MediaNotDecodable);
    }
    #[allow(clippy::cast_precision_loss)]
    Ok((1_u64 << (bits - 1)) as f32)
}

fn flac(file: &[u8], bounds: MediaBounds, clock: Clock) -> Result<Recording, RefusalReason> {
    let not_decodable = |_| RefusalReason::MediaNotDecodable;
    let mut reader = claxon::FlacReader::new(Cursor::new(file)).map_err(not_decodable)?;
    let info = reader.streaminfo();
    let channels = u16::try_from(info.channels).map_err(|_| RefusalReason::MediaNotDecodable)?;
    if info.samples.is_some_and(|samples| {
        samples
            > bounds
                .audio_seconds
                .saturating_mul(u64::from(info.sample_rate))
    }) {
        return Err(RefusalReason::MediaTooLarge);
    }
    let bits = u16::try_from(info.bits_per_sample).map_err(|_| RefusalReason::MediaNotDecodable)?;
    let scale = full_scale(bits)?;
    let mut recording = Recording::new(info.sample_rate, channels, bounds, clock)?;
    for sample in reader.samples() {
        #[allow(clippy::cast_precision_loss)]
        let value = sample.map_err(not_decodable)? as f32 / scale;
        recording.take(value)?;
    }
    Ok(recording)
}

fn mp3(file: &[u8], bounds: MediaBounds, clock: Clock) -> Result<Recording, RefusalReason> {
    // Opening scans the frames for the stream's length, which is judged before a frame is
    // decoded.
    let mut reader = nanomp3::SliceReader::<f32>::new(file);
    let rate = reader.sample_rate();
    let channels = reader
        .channels()
        .map(nanomp3::Channels::num)
        .ok_or(RefusalReason::MediaNotDecodable)?;
    let channels = u16::from(channels);
    if reader
        .total_samples()
        .is_some_and(|samples| samples > bounds.audio_seconds.saturating_mul(u64::from(rate)))
    {
        return Err(RefusalReason::MediaTooLarge);
    }
    let mut recording = Recording::new(rate, channels, bounds, clock)?;
    let mut buffer = vec![0_f32; CHUNK];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|_| RefusalReason::MediaNotDecodable)?;
        if read == 0 {
            break;
        }
        for sample in &buffer[..read] {
            recording.take(*sample)?;
        }
    }
    Ok(recording)
}

fn vorbis(file: &[u8], bounds: MediaBounds, clock: Clock) -> Result<Recording, RefusalReason> {
    let mut stream = VorbisStream::open(file)?;
    let rate = stream.ident.audio_sample_rate;
    let channels = u16::from(stream.ident.audio_channels);
    // A Vorbis stream states no length in its headers: it is cut at the bound as it is read.
    let mut recording = Recording::new(rate, channels, bounds, clock)?;
    while let Some(packet) = stream.next_samples()? {
        // A packet may hold no sample, so the clock is looked at for each.
        clock.check()?;
        for sample in packet {
            recording.take(f32::from(sample) / 32_768.0)?;
        }
    }
    Ok(recording)
}

/// An Ogg Vorbis file, read packet by packet, so that each header is looked at before the
/// decoder is given it (D-F11-121). The decoder's own reader gives it the headers as they are.
struct VorbisStream<'a> {
    packets: ogg::PacketReader<Cursor<&'a [u8]>>,
    serial: u32,
    ident: lewton::header::IdentHeader,
    setup: lewton::header::SetupHeader,
    /// The second half of the packet before, which the next one is added to.
    overlap: lewton::audio::PreviousWindowRight,
    /// How many samples of each channel the stream holds up to here, once a page has said so.
    position: Option<u64>,
}

impl<'a> VorbisStream<'a> {
    fn open(file: &'a [u8]) -> Result<Self, RefusalReason> {
        let mut packets = ogg::PacketReader::new(Cursor::new(file));
        let first = header_packet(&mut packets, None)?;
        let (ident, setup) = vorbis_headers(&mut packets, &first)?;
        // What shares the setup header's page is no part of the sound.
        packets.delete_unread_packets();
        Ok(Self {
            packets,
            serial: first.stream_serial(),
            ident,
            setup,
            overlap: lewton::audio::PreviousWindowRight::new(),
            position: None,
        })
    }

    /// The samples of the next packet, interleaved, or `None` at the end of the file.
    fn next_samples(&mut self) -> Result<Option<Vec<i16>>, RefusalReason> {
        let not_decodable = RefusalReason::MediaNotDecodable;
        let packet = loop {
            let Some(packet) = self.packets.read_packet().map_err(|_| not_decodable)? else {
                return Ok(None);
            };
            if packet.stream_serial() == self.serial {
                break packet;
            }
            // Another stream after this one is played on from its own headers. A packet in the
            // middle of another stream is not this one's.
            if packet.first_in_stream() {
                let (ident, setup) = vorbis_headers(&mut self.packets, &packet)?;
                self.serial = packet.stream_serial();
                self.ident = ident;
                self.setup = setup;
                self.overlap = lewton::audio::PreviousWindowRight::new();
                self.position = None;
            }
        };
        let mut decoded: lewton::samples::InterleavedSamples<i16> =
            lewton::audio::read_audio_packet_generic(
                &self.ident,
                &self.setup,
                &packet.data,
                &mut self.overlap,
            )
            .map_err(|_| not_decodable)?;
        // The last packet is longer than the sound: the page says where that ends.
        if packet.last_in_stream()
            && let Some(position) = self.position
        {
            let left = packet.absgp_page().saturating_sub(position);
            decoded.truncate(usize::try_from(left).unwrap_or(usize::MAX));
        }
        if packet.last_in_page() {
            self.position = Some(packet.absgp_page());
        } else if let Some(position) = &mut self.position {
            *position += decoded.num_samples() as u64;
        }
        Ok(Some(decoded.samples))
    }
}

/// The next packet of the file, or of the stream `serial` in it.
fn header_packet(
    packets: &mut ogg::PacketReader<Cursor<&[u8]>>,
    serial: Option<u32>,
) -> Result<ogg::Packet, RefusalReason> {
    loop {
        let packet = packets
            .read_packet_expected()
            .map_err(|_| RefusalReason::MediaNotDecodable)?;
        if serial.is_none_or(|serial| serial == packet.stream_serial()) {
            return Ok(packet);
        }
    }
}

/// The headers of the stream that `first` begins. The comments between the two are passed over:
/// nothing in them is about the sound.
fn vorbis_headers(
    packets: &mut ogg::PacketReader<Cursor<&[u8]>>,
    first: &ogg::Packet,
) -> Result<(lewton::header::IdentHeader, lewton::header::SetupHeader), RefusalReason> {
    let not_decodable = RefusalReason::MediaNotDecodable;
    let ident = lewton::header::read_header_ident(&first.data).map_err(|_| not_decodable)?;
    let serial = Some(first.stream_serial());
    let comments = header_packet(packets, serial)?;
    if !comments.data.starts_with(b"\x03vorbis") {
        return Err(not_decodable);
    }
    let setup = header_packet(packets, serial)?;
    if !vorbis_setup::may_be_read(&setup.data) {
        return Err(not_decodable);
    }
    let setup = lewton::header::read_header_setup(
        &setup.data,
        ident.audio_channels,
        (ident.blocksize_0, ident.blocksize_1),
    )
    .map_err(|_| not_decodable)?;
    Ok((ident, setup))
}

/// One channel at one rate on its way to another: a windowed sinc whose cut-off is below the lower
/// rate's half, so that nothing above it folds back into what is heard. Each sample is made as
/// soon as the last one it is made of is read, and the source is let go behind it.
struct Resampler {
    from: u64,
    to: u64,
    /// The cut-off, as a share of the source's half rate.
    cutoff: f64,
    /// How far from its centre a sample of the result reaches, in samples of the source.
    half: u64,
    /// The weights of each place between two samples of the source that a sample of the result
    /// can lie at, once one lay there. The places come round again: 48 kHz has one, 44.1 kHz has
    /// 160. Empty where they would be more than [`MOST_WEIGHTS`].
    weights: Vec<Vec<f64>>,
    /// The source's samples from `first_held` on.
    held: Vec<f32>,
    first_held: u64,
    out: Vec<i16>,
}

/// The most weights a resampler keeps: 8 MiB of them.
const MOST_WEIGHTS: u64 = 1 << 20;

/// Where a sample of the result lies in the source: after `whole` samples, and `part` of `to`
/// parts on the way to the next.
#[derive(Clone, Copy)]
struct Place {
    whole: u64,
    part: u64,
}

impl Resampler {
    fn new(from: u32, to: u32) -> Self {
        let cutoff = 0.95 * (f64::from(to) / f64::from(from)).min(1.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let half = (8.0 / cutoff).ceil() as u64;
        let (from, to) = (u64::from(from), u64::from(to));
        let places = to / common_divisor(from, to);
        let kept = if places * (2 * half + 1) <= MOST_WEIGHTS {
            places
        } else {
            0
        };
        Self {
            from,
            to,
            cutoff,
            half,
            weights: (0..kept).map(|_| Vec::new()).collect(),
            held: Vec::new(),
            first_held: 0,
            out: Vec::new(),
        }
    }

    /// How many samples of the source were read.
    fn read(&self) -> u64 {
        self.first_held + self.held.len() as u64
    }

    /// Where the next sample of the result lies.
    fn next_place(&self) -> Place {
        let at = self.out.len() as u64 * self.from;
        Place {
            whole: at / self.to,
            part: at % self.to,
        }
    }

    fn take(&mut self, sample: f32, clock: Clock) -> Result<(), RefusalReason> {
        if self.from == self.to {
            self.out.push(to_16_bits(sample));
            return Ok(());
        }
        self.held.push(sample);
        while self.next_place().whole + self.half < self.read() {
            self.make(clock)?;
        }
        Ok(())
    }

    /// Makes the next sample of the result from what is held of its reach.
    fn make(&mut self, clock: Clock) -> Result<(), RefusalReason> {
        let at = self.out.len();
        if at.is_multiple_of(CHUNK) {
            clock.check()?;
        }
        let place = self.next_place();
        self.let_go_before(place.whole.saturating_sub(self.half));
        let sum = if self.weights.is_empty() {
            self.weighed(place, &self.weights_at(place.part))
        } else {
            let which = at % self.weights.len();
            if self.weights[which].is_empty() {
                self.weights[which] = self.weights_at(place.part);
            }
            self.weighed(place, &self.weights[which])
        };
        #[allow(clippy::cast_possible_truncation)]
        self.out.push(to_16_bits(sum as f32));
        Ok(())
    }

    /// The weight of each sample of the source from `half` before a place to `half` after it.
    fn weights_at(&self, part: u64) -> Vec<f64> {
        #[allow(clippy::cast_precision_loss)]
        let (half, part) = (self.half as f64, part as f64 / self.to as f64);
        (0..=2 * self.half)
            .map(|index| {
                #[allow(clippy::cast_precision_loss)]
                let distance = index as f64 - half - part;
                if distance < -half {
                    return 0.0;
                }
                let x = distance * self.cutoff;
                let sinc = if x.abs() < 1e-12 {
                    1.0
                } else {
                    (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
                };
                let window = 0.5 + 0.5 * (std::f64::consts::PI * distance / half).cos();
                self.cutoff * sinc * window
            })
            .collect()
    }

    /// The source around `place`, each sample at its weight. Before the source's beginning and
    /// after its end there is silence.
    fn weighed(&self, place: Place, weights: &[f64]) -> f64 {
        let before = self.half.saturating_sub(place.whole);
        let first = place.whole.saturating_sub(self.half);
        let skipped = usize::try_from(first - self.first_held).unwrap_or(usize::MAX);
        let weights = weights
            .iter()
            .skip(usize::try_from(before).unwrap_or(usize::MAX));
        let held = self.held.get(skipped..).unwrap_or_default();
        held.iter()
            .zip(weights)
            .map(|(sample, weight)| f64::from(*sample) * weight)
            .sum()
    }

    /// Lets go of the source before `first`, once that is more than what stays.
    fn let_go_before(&mut self, first: u64) {
        let past = usize::try_from(first.saturating_sub(self.first_held)).unwrap_or(usize::MAX);
        let past = past.min(self.held.len());
        if past > CHUNK && past > self.held.len() / 2 {
            self.held.drain(..past);
            self.first_held += past as u64;
        }
    }

    /// The whole result: what is left is made of the source's end.
    fn finish(mut self, clock: Clock) -> Result<Vec<i16>, RefusalReason> {
        if self.from == self.to {
            return Ok(self.out);
        }
        let length = self.read() * self.to / self.from;
        while (self.out.len() as u64) < length {
            self.make(clock)?;
        }
        Ok(self.out)
    }
}

/// The greatest number both can be divided by.
const fn common_divisor(mut one: u64, mut other: u64) -> u64 {
    while other != 0 {
        (one, other) = (other, one % other);
    }
    one
}

/// `sample`, which is between -1 and 1, as one of 16 bits.
fn to_16_bits(sample: f32) -> i16 {
    #[allow(clippy::cast_possible_truncation)]
    let value = (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
    value
}

/// A WAV of `samples` at 16 kHz, one channel, 16 bits.
fn wav_16(samples: &[i16]) -> Vec<u8> {
    let data = u32::try_from(samples.len() * 2).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&data.saturating_add(36).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

// ── images ───────────────────────────────────────────────────────────────────

fn image_to_png(
    file: &[u8],
    bounds: MediaBounds,
    began: Instant,
) -> Result<Vec<u8>, RefusalReason> {
    use image::ImageFormat;

    let not_decodable = |_: std::io::Error| RefusalReason::MediaNotDecodable;
    let image_not_decodable = |_: image::ImageError| RefusalReason::MediaNotDecodable;
    let reader = image::ImageReader::new(Cursor::new(file))
        .with_guessed_format()
        .map_err(not_decodable)?;
    match reader.format() {
        Some(
            ImageFormat::Png
            | ImageFormat::Jpeg
            | ImageFormat::WebP
            | ImageFormat::Gif
            | ImageFormat::Bmp,
        ) => {}
        _ => return Err(RefusalReason::MediaFormatNotSupported),
    }
    // The size the header states, judged before a pixel is made.
    let (width, height) = image::ImageReader::new(Cursor::new(file))
        .with_guessed_format()
        .map_err(not_decodable)?
        .into_dimensions()
        .map_err(image_not_decodable)?;
    if u64::from(width) * u64::from(height) > bounds.image_pixels {
        return Err(RefusalReason::MediaTooLarge);
    }
    let mut reader = reader;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    // Eight bytes a pixel is the most a decoder of these formats holds, and twice that the
    // most it allocates on the way.
    limits.max_alloc = Some(bounds.image_pixels.saturating_mul(16));
    reader.limits(limits);
    let decoded = reader.decode().map_err(|error| match error {
        image::ImageError::Limits(_) => RefusalReason::MediaTooLarge,
        image::ImageError::Unsupported(_) => RefusalReason::MediaFormatNotSupported,
        _ => RefusalReason::MediaNotDecodable,
    })?;
    if began.elapsed() >= bounds.deadline {
        return Err(RefusalReason::MediaTooLarge);
    }
    let rgba = decoded.to_rgba8();
    let mut out = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut out),
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
        image::ExtendedColorType::Rgba8,
    )
    .map_err(image_not_decodable)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds() -> MediaBounds {
        MediaBounds {
            audio_seconds: 1_800,
            image_pixels: 8_192 * 8_192,
            deadline: Duration::from_secs(60),
        }
    }

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/media")
                .join(name),
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    fn audio(name: &str) -> Result<Converted, RefusalReason> {
        convert(MediaHelper::AudioToWav16k, &fixture(name), bounds())
    }

    fn image(name: &str) -> Result<Converted, RefusalReason> {
        convert(MediaHelper::ImageToPng, &fixture(name), bounds())
    }

    /// The samples of a WAV this module wrote: 16 kHz, one channel, 16 bits.
    fn samples_of(wav: &[u8]) -> usize {
        let reader = hound::WavReader::new(Cursor::new(wav)).unwrap();
        let spec = reader.spec();
        assert_eq!(
            (spec.sample_rate, spec.channels, spec.bits_per_sample),
            (16_000, 1, 16)
        );
        assert_eq!(spec.sample_format, hound::SampleFormat::Int);
        reader.duration() as usize
    }

    #[test]
    fn every_accepted_recording_becomes_16_khz_mono_16_bit_wav() {
        // Each fixture is a quarter of a second, or 12 frames of 1,152 samples at 44.1 kHz.
        for (name, seconds) in [
            ("tone-int16-stereo-44100.wav", 0.25),
            ("tone-float32-mono-48000.wav", 0.25),
            ("tone-stereo-22050.flac", 0.25),
            ("silence-mono-44100.mp3", 12.0 * 1152.0 / 44_100.0),
            ("silence-mono-16000.ogg", 119.0 * 128.0 / 16_000.0),
        ] {
            let converted = audio(name).unwrap_or_else(|reason| panic!("{name}: {reason:?}"));
            assert_eq!(converted.content_type, "audio/wav");
            let samples = samples_of(&converted.bytes);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let expected = (seconds * 16_000.0) as usize;
            assert!(
                samples.abs_diff(expected) <= 1_200,
                "{name}: {samples} samples, about {expected} expected"
            );
        }
        // A tone keeps its loudness through the conversion: not silence, not clipped.
        let converted = audio("tone-int16-stereo-44100.wav").unwrap();
        let mut reader = hound::WavReader::new(Cursor::new(&converted.bytes)).unwrap();
        let loudest = reader
            .samples::<i16>()
            .map(|sample| sample.unwrap().unsigned_abs())
            .max()
            .unwrap();
        // The tone is half of full scale on the left, a quarter on the right: three eighths mixed.
        assert!((11_000..14_000).contains(&loudest), "{loudest}");
    }

    #[test]
    fn a_format_without_a_decoder_is_not_supported() {
        for name in [
            "not-converted.aac",
            "not-converted.m4a",
            "not-converted.opus",
        ] {
            assert_eq!(
                audio(name),
                Err(RefusalReason::MediaFormatNotSupported),
                "{name}"
            );
        }
        assert_eq!(
            image("not-converted.tiff"),
            Err(RefusalReason::MediaFormatNotSupported)
        );
        // Text is no recording and no image.
        let text = b"this is not a file of any format";
        for helper in [MediaHelper::AudioToWav16k, MediaHelper::ImageToPng] {
            assert_eq!(
                convert(helper, text, bounds()),
                Err(RefusalReason::MediaFormatNotSupported)
            );
        }
    }

    #[test]
    fn a_header_that_promises_ten_hours_is_refused_first() {
        for name in ["ten-hours.wav", "ten-hours.flac"] {
            let began = Instant::now();
            assert_eq!(audio(name), Err(RefusalReason::MediaTooLarge), "{name}");
            // Refused from the header: not one of the samples behind it was decoded.
            assert!(began.elapsed() < Duration::from_secs(5));
        }
        // And a recording past the bound by its samples is cut at the bound.
        let tight = MediaBounds {
            audio_seconds: 0,
            ..bounds()
        };
        for name in ["silence-mono-16000.ogg", "silence-mono-44100.mp3"] {
            assert_eq!(
                convert(MediaHelper::AudioToWav16k, &fixture(name), tight),
                Err(RefusalReason::MediaTooLarge),
                "{name}"
            );
        }
        assert_eq!(
            image("ten-gigapixels.png"),
            Err(RefusalReason::MediaTooLarge)
        );
    }

    #[test]
    fn every_accepted_image_becomes_png_with_alpha() {
        for name in [
            "gradient.png",
            "gradient.jpg",
            "gradient.webp",
            "gradient-two-frames.gif",
            "gradient.bmp",
        ] {
            let converted = image(name).unwrap_or_else(|reason| panic!("{name}: {reason:?}"));
            assert_eq!(converted.content_type, "image/png");
            let decoded = image::load_from_memory(&converted.bytes).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (16, 12), "{name}");
            assert_eq!(decoded.color(), image::ColorType::Rgba8, "{name}");
        }
        // A GIF's first frame, not its second (which is red).
        let converted = image("gradient-two-frames.gif").unwrap();
        let decoded = image::load_from_memory(&converted.bytes)
            .unwrap()
            .to_rgba8();
        assert_ne!(decoded.get_pixel(0, 0).0[..3], [255, 0, 0]);
    }

    #[test]
    fn a_truncated_or_corrupt_file_of_each_format_is_not_decodable() {
        let not_decodable = Err(RefusalReason::MediaNotDecodable);
        let audio_bytes = |bytes: &[u8]| convert(MediaHelper::AudioToWav16k, bytes, bounds());
        let image_bytes = |bytes: &[u8]| convert(MediaHelper::ImageToPng, bytes, bounds());
        for name in [
            "tone-int16-stereo-44100.wav",
            "tone-stereo-22050.flac",
            "silence-mono-44100.mp3",
            "silence-mono-16000.ogg",
        ] {
            let whole = fixture(name);
            // Cut short: its header and less than a frame.
            assert_eq!(audio_bytes(&whole[..60]), not_decodable, "{name} cut");
            // Corrupt: what says it is this format kept, what it says of itself nonsense.
            let mut corrupt = whole.clone();
            match name.rsplit('.').next() {
                // The format chunk's length.
                Some("wav") => corrupt[16..20].fill(0xFF),
                // Every frame after the stream's information.
                Some("flac") => corrupt[42..].fill(0xA5),
                // Every frame's rate: the one value the standard reserves.
                Some("mp3") => {
                    for frame in corrupt.chunks_mut(417) {
                        frame[2] = 0xFC;
                    }
                }
                // The setup header, whose page's checksum then fails.
                _ => corrupt[100..].fill(0xA5),
            }
            assert_eq!(audio_bytes(&corrupt), not_decodable, "{name} corrupt");
        }
        for name in [
            "gradient.png",
            "gradient.jpg",
            "gradient.webp",
            "gradient-two-frames.gif",
            "gradient.bmp",
        ] {
            let whole = fixture(name);
            assert_eq!(
                image_bytes(&whole[..whole.len() / 2]),
                not_decodable,
                "{name} cut"
            );
            let mut corrupt = whole.clone();
            if name.rsplit('.').next() == Some("bmp") {
                // A bitmap's pixels are any bytes: what it says of itself is its header.
                corrupt[14..30].fill(0xA5);
            } else {
                let middle = whole.len() / 3;
                corrupt[middle..].fill(0xA5);
            }
            assert_eq!(image_bytes(&corrupt), not_decodable, "{name} corrupt");
        }
    }

    fn no_hurry() -> Clock {
        Clock {
            began: Instant::now(),
            deadline: Duration::from_secs(600),
        }
    }

    /// A sound that is different at every sample, and the same at every run.
    #[allow(clippy::cast_precision_loss)]
    fn noise(samples: usize) -> impl Iterator<Item = f32> {
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        (0..samples).map(move |_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 40) as f32 / (1_u64 << 23) as f32 - 1.0
        })
    }

    /// The whole of `source` at 16 kHz, each sample made with all of the source at hand: what
    /// reading it bit by bit has to come to.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    fn resampled_whole(source: &[f32], from: u32) -> Vec<i16> {
        let ratio = f64::from(from) / f64::from(RATE);
        let cutoff = 0.95 * (f64::from(RATE) / f64::from(from)).min(1.0);
        let half = (8.0 / cutoff).ceil();
        let length = (source.len() as f64 / ratio).floor() as usize;
        let one = |at: usize| {
            let centre = at as f64 * ratio;
            let first = (centre - half).ceil().max(0.0) as usize;
            let last = ((centre + half).floor() as usize).min(source.len() - 1);
            let mut sum = 0.0_f64;
            for (index, sample) in source.iter().enumerate().take(last + 1).skip(first) {
                let distance = index as f64 - centre;
                let angle = std::f64::consts::PI * distance * cutoff;
                let sinc = if angle == 0.0 {
                    1.0
                } else {
                    angle.sin() / angle
                };
                let window = 0.5 + 0.5 * (std::f64::consts::PI * distance / half).cos();
                sum += f64::from(*sample) * cutoff * sinc * window;
            }
            to_16_bits(sum as f32)
        };
        (0..length).map(one).collect()
    }

    #[test]
    fn a_recording_resampled_as_it_is_read_is_the_one_resampled_whole() {
        let source: Vec<f32> = noise(30_011).collect();
        for from in [
            8_000, 11_025, 22_050, 44_100, 48_000, 96_000, 192_000, 655_350, 1_600_001,
        ] {
            let mut resampler = Resampler::new(from, RATE);
            for sample in &source {
                resampler.take(*sample, no_hurry()).unwrap();
            }
            let streamed = resampler.finish(no_hurry()).unwrap();
            let whole = resampled_whole(&source, from);
            assert_eq!(streamed.len(), whole.len(), "{from} Hz");
            let apart = streamed
                .iter()
                .zip(&whole)
                .map(|(one, other)| one.abs_diff(*other))
                .max();
            assert!(apart <= Some(1), "{from} Hz: {apart:?} apart");
        }
        // At the result's own rate each sample is passed on as it is.
        let mut even = Resampler::new(RATE, RATE);
        for sample in &source {
            even.take(*sample, no_hurry()).unwrap();
        }
        let passed: Vec<i16> = source.iter().copied().map(to_16_bits).collect();
        assert_eq!(even.finish(no_hurry()).unwrap(), passed);
    }

    #[test]
    fn what_is_held_of_a_recording_does_not_grow_with_its_rate_or_its_channels() {
        let mut recording = Recording::new(655_350, 8, bounds(), no_hurry()).unwrap();
        let samples = 4_000_000;
        for sample in noise(samples) {
            recording.take(sample).unwrap();
        }
        // Half a million frames were read, and a few of the last are kept.
        assert!(recording.resampler.held.capacity() <= 4 * CHUNK);
        let made = recording.finish().unwrap();
        assert_eq!(samples_of(&made), samples / 8 * 16_000 / 655_350);
    }

    /// The Ogg file `packets` make, one page each, all of one stream.
    fn ogg_of(packets: Vec<Vec<u8>>) -> Vec<u8> {
        let mut writer = ogg::PacketWriter::new(Vec::new());
        for packet in packets {
            let end = ogg::PacketWriteEndInfo::EndPage;
            writer
                .write_packet(packet.into_boxed_slice(), 1, end, 0)
                .unwrap();
        }
        writer.into_inner()
    }

    /// The packets of the fixture: the three headers, then the sound.
    fn vorbis_packets() -> Vec<Vec<u8>> {
        let file = fixture("silence-mono-16000.ogg");
        let mut reader = ogg::PacketReader::new(Cursor::new(file));
        std::iter::from_fn(|| reader.read_packet().unwrap().map(|packet| packet.data)).collect()
    }

    #[test]
    fn what_a_vorbis_header_states_is_held_to_what_is_there() {
        let recording = |bytes: &[u8]| convert(MediaHelper::AudioToWav16k, bytes, bounds());
        assert!(recording(&ogg_of(vorbis_packets())).is_ok());
        // A count of comments far past the packet: the comments are passed over, and the sound
        // is there.
        let mut comments = vorbis_packets();
        let vendor = u32::from_le_bytes(comments[1][7..11].try_into().unwrap()) as usize;
        let count = 11 + vendor;
        comments[1][count..count + 4].fill(0xFF);
        assert!(recording(&ogg_of(comments)).is_ok());
        // A code book of 16 million entries of 65,535 numbers each, stated in 17 bytes.
        let mut books = vorbis_packets();
        books[2].truncate(8);
        let mut book = vec![
            0x42, 0x43, 0x56, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xE9, 0xFF, 0xFF, 0x7F,
        ];
        book.resize(40, 0);
        books[2].extend_from_slice(&book);
        assert_eq!(
            recording(&ogg_of(books)),
            Err(RefusalReason::MediaNotDecodable)
        );
        assert!(audio("silence-mono-16000.ogg").is_ok());
    }

    #[test]
    fn a_stream_after_the_first_is_played_on_from_its_own_headers() {
        let one = fixture("silence-mono-16000.ogg");
        let mut writer = ogg::PacketWriter::new(Vec::new());
        for packet in vorbis_packets() {
            let end = ogg::PacketWriteEndInfo::EndPage;
            writer
                .write_packet(packet.into_boxed_slice(), 7, end, 0)
                .unwrap();
        }
        let both = [one.as_slice(), &writer.into_inner()].concat();
        let converted = convert(MediaHelper::AudioToWav16k, &both, bounds()).unwrap();
        let alone = audio("silence-mono-16000.ogg").unwrap();
        let ratio = samples_of(&converted.bytes) / samples_of(&alone.bytes);
        assert_eq!(ratio, 2);
    }

    #[test]
    fn a_decoder_that_panics_is_a_file_that_cannot_be_decoded_and_the_next_one_converts() {
        let panicked = guarded(|| panic!("a decoder that fails on a hostile file"));
        assert_eq!(panicked, Err(RefusalReason::MediaNotDecodable));
        assert!(audio("tone-float32-mono-48000.wav").is_ok());
    }

    #[test]
    fn a_conversion_past_its_deadline_is_too_large() {
        let none = MediaBounds {
            deadline: Duration::ZERO,
            ..bounds()
        };
        assert_eq!(
            convert(
                MediaHelper::AudioToWav16k,
                &fixture("tone-int16-stereo-44100.wav"),
                none
            ),
            Err(RefusalReason::MediaTooLarge)
        );
    }
}
