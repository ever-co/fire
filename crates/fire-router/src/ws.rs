// SPDX-License-Identifier: Apache-2.0
//! `ws_proxy`: a realtime session is two WebSocket connections joined, frame for frame (spec F11, D-F11-48,
//! D-F11-108 … D-F11-114).
//!
//! The engine's WebSocket is opened first; only when it has answered `101` is the client's
//! answered `101`, with Fire's own accept. No extension is negotiated on either side, so every
//! frame is a plain one, and the frames cross as bytes: each frame's header is read — to hold
//! `max_frame_bytes` and to see a close — and nothing of its payload. Fire sends nothing of its
//! own but, when it ends a session, a close frame whose status says why.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use fire_net::loopback::{Duplex, DuplexRead};
use fire_types::ServiceId;

/// How long one side is looked at before the other is.
pub(crate) const LOOK: Duration = Duration::from_millis(5);

/// A close frame's status: normal.
pub(crate) const CLOSE_NORMAL: u16 = 1000;
/// A close frame's status: the endpoint goes away — the session idled or lasted too long.
pub(crate) const CLOSE_GOING_AWAY: u16 = 1001;
/// A close frame's status: a message too big to take.
pub(crate) const CLOSE_TOO_BIG: u16 = 1009;
/// A close frame's status: the other end failed.
pub(crate) const CLOSE_FAILED: u16 = 1011;

/// What the bytes of one direction said, as far as Fire reads them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seen {
    /// Nothing but frames on their way.
    Nothing,
    /// A close frame began.
    Close,
    /// A frame's header states more than `max_frame_bytes`.
    TooBig,
}

/// The headers of one direction's frames, read as their bytes go by.
#[derive(Debug, Default)]
pub(crate) struct Frames {
    /// A header's bytes as they arrive, held until it is whole.
    header: Vec<u8>,
    /// The bytes of the current frame's payload still to come.
    payload: u64,
}

impl Frames {
    /// Reads the frame headers in `bytes` and puts in `passing` what may cross now. `max` is
    /// the largest payload a frame may state.
    ///
    /// A header crosses only once it is whole and its length has been held to `max`
    /// (D-F11-117): its first bytes are kept back until then, so that a frame that is refused
    /// sends nothing of itself, and the close Fire sends in its place is read as a close. What
    /// came before that frame crosses; nothing after it does.
    pub(crate) fn read(&mut self, mut bytes: &[u8], max: u64, passing: &mut Vec<u8>) -> Seen {
        passing.clear();
        let mut seen = Seen::Nothing;
        while !bytes.is_empty() {
            if self.payload > 0 {
                let taken = usize::try_from(self.payload)
                    .unwrap_or(usize::MAX)
                    .min(bytes.len());
                passing.extend_from_slice(&bytes[..taken]);
                self.payload -= taken as u64;
                bytes = &bytes[taken..];
                continue;
            }
            self.header.push(bytes[0]);
            bytes = &bytes[1..];
            let Some((length, size)) = header_length(&self.header) else {
                continue;
            };
            if self.header.len() < size {
                continue;
            }
            if length > max {
                self.header.clear();
                return Seen::TooBig;
            }
            if self.header[0] & 0x0F == 0x8 {
                seen = Seen::Close;
            }
            passing.extend_from_slice(&self.header);
            self.header.clear();
            self.payload = length;
        }
        seen
    }

    /// Whether what crossed ends with a whole frame, so that a frame of Fire's own may follow
    /// it. A header held back never crossed; a payload half sent did.
    pub(crate) fn between_frames(&self) -> bool {
        self.payload == 0
    }
}

/// The payload length a frame's header states and the header's whole size, once enough of it
/// is there to say (RFC 6455 §5.2).
fn header_length(header: &[u8]) -> Option<(u64, usize)> {
    let second = *header.get(1)?;
    let masked = if second & 0x80 == 0 { 0 } else { 4 };
    let (length, extended) = match second & 0x7F {
        126 => (
            u64::from(u16::from_be_bytes([*header.get(2)?, *header.get(3)?])),
            2,
        ),
        127 => {
            let bytes: [u8; 8] = header.get(2..10)?.try_into().ok()?;
            (u64::from_be_bytes(bytes), 8)
        }
        short => (u64::from(short), 0),
    };
    Some((length, 2 + extended + masked))
}

/// A close frame with `status`. To an engine a frame is masked, as a client's must be; to a
/// client it is not, as a server's must not be.
pub(crate) fn close_frame(status: u16, mask: Option<[u8; 4]>) -> Vec<u8> {
    let payload = status.to_be_bytes();
    let mut frame = vec![0x88];
    match mask {
        None => {
            frame.push(2);
            frame.extend_from_slice(&payload);
        }
        Some(mask) => {
            frame.push(0x80 | 2);
            frame.extend_from_slice(&mask);
            frame.extend(
                payload
                    .iter()
                    .zip(mask.iter().cycle())
                    .map(|(byte, key)| byte ^ key),
            );
        }
    }
    frame
}

/// Why a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ended {
    /// Both sides closed.
    Closed,
    /// The client went away.
    ClientGone,
    /// The engine went away, or failed.
    EngineGone,
    /// No frame either way for `ws_idle`.
    Idle,
    /// The session lasted `ws_max_session`.
    TooLong,
    /// A frame stated more than `max_frame_bytes`.
    TooBig,
}

/// The client's side of a session, as the server hands it: bytes each way.
pub trait ClientSocket {
    /// Reads what the client sent, waiting at most `wait`. `Ok(None)`: nothing yet;
    /// `Ok(Some(0))`: the client closed.
    fn read(&mut self, buffer: &mut [u8], wait: Duration) -> std::io::Result<Option<usize>>;
    /// Writes `bytes` to the client whole.
    fn send(&mut self, bytes: &[u8]) -> std::io::Result<()>;
}

/// The sessions each instance holds.
#[derive(Debug, Default)]
pub(crate) struct Sessions(Mutex<BTreeMap<ServiceId, u32>>);

/// One session counted. Dropping it frees its place.
pub(crate) struct Session<'a> {
    sessions: &'a Sessions,
    service: ServiceId,
}

impl Sessions {
    /// Counts one more session of `service`, which holds at most `most` (`None`: no bound of
    /// its own). `None`: it holds as many as it may.
    pub(crate) fn take(&self, service: ServiceId, most: Option<u32>) -> Option<Session<'_>> {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let count = held.entry(service).or_default();
        if most.is_some_and(|most| *count >= most) {
            return None;
        }
        *count += 1;
        Some(Session {
            sessions: self,
            service,
        })
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        let mut held = self
            .sessions
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = held.get_mut(&self.service) {
            *count = count.saturating_sub(1);
        }
    }
}

/// The bounds a session keeps.
pub(crate) struct Bounds {
    pub(crate) idle: Duration,
    pub(crate) longest: Duration,
    pub(crate) frame: u64,
    pub(crate) write: Duration,
}

/// Bytes that crossed each way.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Crossed {
    pub(crate) to_engine: u64,
    pub(crate) to_client: u64,
}

/// Relays frames between `client` and `engine` until the session ends.
pub(crate) fn relay(
    client: &mut dyn ClientSocket,
    engine: &mut Duplex,
    bounds: &Bounds,
    mask: [u8; 4],
) -> (Ended, Crossed) {
    let began = Instant::now();
    let mut last = Instant::now();
    let mut crossed = Crossed::default();
    let (mut from_client, mut from_engine) = (Frames::default(), Frames::default());
    let (mut client_closed, mut engine_closed) = (false, false);
    let mut buffer = vec![0_u8; 64 << 10];
    let mut passing = Vec::with_capacity(buffer.len());
    let ended = loop {
        if client_closed && engine_closed {
            break Ended::Closed;
        }
        if began.elapsed() >= bounds.longest {
            break Ended::TooLong;
        }
        if last.elapsed() >= bounds.idle {
            break Ended::Idle;
        }
        // The client's frames, masked by the client, are valid frames to the engine.
        match client.read(&mut buffer, LOOK) {
            Ok(Some(0)) | Err(_) => break Ended::ClientGone,
            Ok(Some(read)) => {
                last = Instant::now();
                let seen = from_client.read(&buffer[..read], bounds.frame, &mut passing);
                if !passing.is_empty() {
                    if engine.write(&passing, bounds.write).is_err() {
                        break Ended::EngineGone;
                    }
                    crossed.to_engine += passing.len() as u64;
                }
                match seen {
                    Seen::TooBig => break Ended::TooBig,
                    Seen::Close => client_closed = true,
                    Seen::Nothing => {}
                }
            }
            Ok(None) => {}
        }
        // The engine's, unmasked, are valid frames to the client.
        match engine.read(&mut buffer, LOOK) {
            Ok(DuplexRead::Closed) | Err(_) => {
                break if engine_closed {
                    Ended::Closed
                } else {
                    Ended::EngineGone
                };
            }
            Ok(DuplexRead::Bytes(read)) => {
                last = Instant::now();
                let seen = from_engine.read(&buffer[..read], bounds.frame, &mut passing);
                if !passing.is_empty() {
                    if client.send(&passing).is_err() {
                        break Ended::ClientGone;
                    }
                    crossed.to_client += passing.len() as u64;
                }
                match seen {
                    Seen::TooBig => break Ended::TooBig,
                    Seen::Close => engine_closed = true,
                    Seen::Nothing => {}
                }
            }
            Ok(DuplexRead::NotYet) => {}
        }
    };
    // A session Fire ends is ended with a close that says why, to each side still there — when
    // what that side was sent ends with a whole frame. In the middle of one, a close would be
    // read as the rest of it: that side's connection is only dropped (D-F11-117).
    let status = match ended {
        Ended::Closed => None,
        Ended::Idle | Ended::TooLong => Some(CLOSE_GOING_AWAY),
        Ended::TooBig => Some(CLOSE_TOO_BIG),
        Ended::EngineGone => Some(CLOSE_FAILED),
        Ended::ClientGone => Some(CLOSE_NORMAL),
    };
    if let Some(status) = status {
        if ended != Ended::ClientGone && !client_closed && from_engine.between_frames() {
            let _ = client.send(&close_frame(status, None));
        }
        if ended != Ended::EngineGone && !engine_closed && from_client.between_frames() {
            let _ = engine.write(&close_frame(status, Some(mask)), bounds.write);
        }
    }
    (ended, crossed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frames_header_is_read_and_its_payload_is_not() {
        let mut frames = Frames::default();
        let mut passing = Vec::new();
        // A masked text frame of five bytes, whose payload holds what looks like a close.
        let frame = [0x81, 0x85, 1, 2, 3, 4, 0x88, 0x88, 0x88, 0x88, 0x88];
        assert_eq!(frames.read(&frame, 1 << 20, &mut passing), Seen::Nothing);
        assert_eq!(passing, frame);
        // Split anywhere, the same, and every byte crosses once.
        let mut split = Frames::default();
        let mut crossed = Vec::new();
        for byte in frame {
            assert_eq!(split.read(&[byte], 1 << 20, &mut passing), Seen::Nothing);
            crossed.extend_from_slice(&passing);
        }
        assert_eq!(crossed, frame);
        // A close, then a frame of 16 bits of length and one of 64.
        let close = close_frame(1000, None);
        assert_eq!(frames.read(&close, 1 << 20, &mut passing), Seen::Close);
        assert_eq!(passing, close);
        let mut long = vec![0x82, 126];
        long.extend_from_slice(&300_u16.to_be_bytes());
        long.extend(std::iter::repeat_n(0_u8, 300));
        assert_eq!(frames.read(&long, 1 << 20, &mut passing), Seen::Nothing);
        assert_eq!(passing, long);
        let mut huge = vec![0x82, 127];
        huge.extend_from_slice(&(17_u64 << 20).to_be_bytes());
        assert_eq!(frames.read(&huge, 16 << 20, &mut passing), Seen::TooBig);
        assert_eq!(passing, [0_u8; 0]);
    }

    #[test]
    fn a_header_crosses_only_once_it_is_whole_and_held_to_the_bound() {
        let mut passing = Vec::new();
        // A frame too big, its header arriving a few bytes at a time: none of it crosses.
        let mut huge = vec![0x82, 127];
        huge.extend_from_slice(&(17_u64 << 20).to_be_bytes());
        let mut frames = Frames::default();
        for part in [&huge[..1], &huge[1..3], &huge[3..9]] {
            assert_eq!(frames.read(part, 16 << 20, &mut passing), Seen::Nothing);
            assert_eq!(passing, [0_u8; 0]);
        }
        assert_eq!(
            frames.read(&huge[9..], 16 << 20, &mut passing),
            Seen::TooBig
        );
        assert_eq!(passing, [0_u8; 0]);
        // A whole frame before it in the same read crosses; the refused one does not.
        let small = [0x81, 0x82, 1, 2, 3, 4, b'h' ^ 1, b'i' ^ 2];
        let mut frames = Frames::default();
        let read = [&small[..], &huge[..]].concat();
        assert_eq!(frames.read(&read, 16 << 20, &mut passing), Seen::TooBig);
        assert_eq!(passing, small);
        // A header split across reads crosses whole, with the read that completes it.
        let mut frames = Frames::default();
        assert_eq!(
            frames.read(&small[..3], 1 << 20, &mut passing),
            Seen::Nothing
        );
        assert_eq!(passing, [0_u8; 0]);
        assert_eq!(
            frames.read(&small[3..], 1 << 20, &mut passing),
            Seen::Nothing
        );
        assert_eq!(passing, small);
        assert!(frames.between_frames());
        // Half a payload sent: no frame of Fire's may follow it.
        assert_eq!(
            frames.read(&small[..7], 1 << 20, &mut passing),
            Seen::Nothing
        );
        assert_eq!(passing, small[..7]);
        assert!(!frames.between_frames());
    }

    #[test]
    fn a_close_to_an_engine_is_masked_and_to_a_client_is_not() {
        assert_eq!(close_frame(1009, None), [0x88, 2, 0x03, 0xF1]);
        let masked = close_frame(1009, Some([0xFF, 0x00, 0xFF, 0x00]));
        assert_eq!(masked, [0x88, 0x82, 0xFF, 0x00, 0xFF, 0x00, 0xFC, 0xF1]);
    }
}
