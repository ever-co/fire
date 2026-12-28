// SPDX-License-Identifier: Apache-2.0
//! The event stream's framing (spec F12, D-F12-18), read as the page reads it (F13 D-F13-9,
//! A-F13-7): bytes in whatever pieces the socket gives them, events out; `hello` first; a line
//! that starts with `:` is a comment and not an event.

/// One thing the stream said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// An event, its name and its data as text.
    Event {
        /// The event's name; `message` where none was given.
        event: String,
        /// Its data lines, joined by line breaks.
        data: String,
    },
    /// A comment: a sign of life, or `lifetime reached` before the server ends the stream.
    Comment(String),
}

/// The comment the server sends before it ends a stream that has lived its time.
pub const LIFETIME_REACHED: &str = "lifetime reached";

/// Decodes the bytes of a stream into frames, whatever the size of the pieces.
#[derive(Debug, Default)]
pub struct Decoder {
    pending: Vec<u8>,
    event: String,
    data: Vec<String>,
    has_id: bool,
}

impl Decoder {
    /// A decoder at the start of a stream.
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a piece; returns every frame it completes.
    pub fn feed(&mut self, piece: &[u8]) -> Vec<Frame> {
        self.pending.extend_from_slice(piece);
        let mut frames = Vec::new();
        while let Some(end) = self
            .pending
            .iter()
            .position(|byte| *byte == b'\n' || *byte == b'\r')
        {
            // A carriage return at the very end may be the first half of a line break.
            if self.pending[end] == b'\r' && end == self.pending.len() - 1 {
                break;
            }
            let line = String::from_utf8_lossy(&self.pending[..end]).into_owned();
            let width = if self.pending[end] == b'\r' && self.pending.get(end + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
            self.pending.drain(..end + width);
            if let Some(frame) = self.line(&line) {
                frames.push(frame);
            }
        }
        frames
    }

    fn line(&mut self, line: &str) -> Option<Frame> {
        if line.is_empty() {
            if self.event.is_empty() && self.data.is_empty() && !self.has_id {
                return None;
            }
            let event = if self.event.is_empty() {
                "message".to_owned()
            } else {
                std::mem::take(&mut self.event)
            };
            let data = std::mem::take(&mut self.data).join("\n");
            self.has_id = false;
            return Some(Frame::Event { event, data });
        }
        if let Some(comment) = line.strip_prefix(':') {
            return Some(Frame::Comment(comment.trim().to_owned()));
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => value.clone_into(&mut self.event),
            "data" => self.data.push(value.to_owned()),
            "id" => self.has_id = true,
            // A field this reader does not know is ignored, as the framing asks.
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    const STREAM: &str = "event: hello\ndata: {\"api_version\":\"v1\",\"heartbeat_s\":15,\"lifetime_s\":3600}\n\n: keep-alive\n\nid: 7\r\nevent: setup\r\ndata: {\"offers\":[\"plan\"]}\r\n\r\nid: 8\nevent: state_entered\ndata: {\"a\":1}\ndata: {\"b\":2}\n\n: lifetime reached\n";

    fn all(pieces: &[&[u8]]) -> Vec<Frame> {
        let mut decoder = Decoder::new();
        pieces
            .iter()
            .flat_map(|piece| decoder.feed(piece))
            .collect()
    }

    #[test]
    fn every_chunk_boundary_gives_the_same_events() {
        let whole = all(&[STREAM.as_bytes()]);
        assert_eq!(whole.len(), 5);
        let bytes = STREAM.as_bytes();
        for cut in 0..bytes.len() {
            assert_eq!(all(&[&bytes[..cut], &bytes[cut..]]), whole, "cut at {cut}");
        }
        let one_by_one: Vec<&[u8]> = bytes.chunks(1).collect();
        assert_eq!(all(&one_by_one), whole);
    }

    #[test]
    fn hello_comes_first() {
        let frames = all(&[STREAM.as_bytes()]);
        assert!(matches!(&frames[0], Frame::Event { event, .. } if event == "hello"));
        assert!(
            matches!(&frames[3], Frame::Event { event, data } if event == "state_entered" && data == "{\"a\":1}\n{\"b\":2}")
        );
    }

    #[test]
    fn a_comment_is_not_an_event() {
        let frames = all(&[STREAM.as_bytes()]);
        assert_eq!(frames[1], Frame::Comment("keep-alive".to_owned()));
        assert_eq!(frames[4], Frame::Comment(LIFETIME_REACHED.to_owned()));
        assert_eq!(
            frames
                .iter()
                .filter(|frame| matches!(frame, Frame::Event { .. }))
                .count(),
            3
        );
    }
}
