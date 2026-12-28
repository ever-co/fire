// SPDX-License-Identifier: Apache-2.0
//! Streaming for display, and the loop detector that watches it (spec F07, D-F07-9).
//!
//! A stream exists so the setup view has something to show while a small model thinks. **No
//! partial text is ever parsed as an action**: the action comes from the completed document and
//! goes through the validator like every other.
//!
//! While the text arrives, the detector watches for the two ways a small model fails loudly — it
//! repeats itself, or it never stops — and cuts the call off rather than paying for either.

use std::collections::BTreeMap;

use crate::context::tokens;
use crate::error::InvalidCode;
use crate::validate::Invalid;

/// How many times the same line may repeat before it is a loop.
pub const MAX_LINE_REPEATS: usize = 4;
/// How many times the same short segment may repeat before it is a loop.
pub const MAX_SEGMENT_REPEATS: usize = 4;
/// How long that segment is, in characters.
pub const SEGMENT_CHARS: usize = 40;
/// The most tokens an answer may be before it is cut off.
pub const OUTPUT_TOKENS_MAX: usize = 2000;

/// One thing that happened while an answer was produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    /// More text for the display.
    Text(String),
    /// The answer is complete.
    Done,
}

/// Watches a stream for the two ways it goes wrong.
///
/// The thresholds are constants of the detector, not knowledge about any model, so they stay in
/// code (spec F07, Q-F07-9).
#[derive(Debug, Clone, Default)]
pub struct LoopDetector {
    text: String,
    lines: BTreeMap<String, usize>,
    pending: String,
}

impl LoopDetector {
    /// A detector that has seen nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the next piece of text. `Err` means the call must be cut off now.
    pub fn observe(&mut self, chunk: &str) -> Result<(), Invalid> {
        self.text.push_str(chunk);
        self.pending.push_str(chunk);
        while let Some(end) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=end).collect();
            let line = line.trim().to_owned();
            if line.is_empty() {
                continue;
            }
            let seen = self.lines.entry(line).or_insert(0);
            *seen += 1;
            if *seen > MAX_LINE_REPEATS {
                return Err(Invalid::new(InvalidCode::Loop, "answer"));
            }
        }
        if tokens(&self.text) > OUTPUT_TOKENS_MAX {
            return Err(Invalid::new(InvalidCode::Loop, "answer"));
        }
        self.check_segment()
    }

    /// The last [`SEGMENT_CHARS`] characters, counted over everything seen so far.
    fn check_segment(&self) -> Result<(), Invalid> {
        let chars: Vec<char> = self.text.chars().collect();
        if chars.len() < SEGMENT_CHARS * 2 {
            return Ok(());
        }
        let segment: String = chars[chars.len() - SEGMENT_CHARS..].iter().collect();
        if segment.trim().is_empty() {
            return Ok(());
        }
        if self.text.matches(segment.as_str()).count() > MAX_SEGMENT_REPEATS {
            return Err(Invalid::new(InvalidCode::Loop, "answer"));
        }
        Ok(())
    }

    /// Everything seen so far.
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// Collects a stream into the document the validator is given.
#[derive(Debug, Clone, Default)]
pub struct StreamCollector {
    detector: LoopDetector,
    events: Vec<StreamEvent>,
    done: bool,
}

impl StreamCollector {
    /// A collector that has seen nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the next event. `Err` means the call must be cut off now.
    pub fn take(&mut self, event: StreamEvent) -> Result<(), Invalid> {
        match &event {
            StreamEvent::Text(chunk) => {
                self.detector.observe(chunk)?;
            }
            StreamEvent::Done => self.done = true,
        }
        self.events.push(event);
        Ok(())
    }

    /// The events so far, for the display.
    pub fn events(&self) -> &[StreamEvent] {
        &self.events
    }

    /// The text so far.
    pub fn text(&self) -> &str {
        self.detector.text()
    }

    /// Whether the far side said the answer was complete.
    pub const fn is_done(&self) -> bool {
        self.done
    }

    /// The completed document, or the refusal a stream that stopped early earns.
    pub fn finish(self) -> Result<String, Invalid> {
        if !self.done {
            return Err(Invalid::new(InvalidCode::Truncated, "answer"));
        }
        Ok(self.detector.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_complete_stream_gives_back_its_text() {
        let mut collector = StreamCollector::new();
        collector
            .take(StreamEvent::Text("{\"action\":".to_owned()))
            .unwrap();
        collector
            .take(StreamEvent::Text("\"note\",\"text\":\"hello\"}".to_owned()))
            .unwrap();
        assert!(!collector.is_done());
        collector.take(StreamEvent::Done).unwrap();
        assert_eq!(collector.events().len(), 3);
        assert_eq!(
            collector.finish().unwrap(),
            "{\"action\":\"note\",\"text\":\"hello\"}"
        );
    }

    #[test]
    fn a_stream_that_stops_early_is_truncated() {
        let mut collector = StreamCollector::new();
        collector
            .take(StreamEvent::Text("{\"action\":\"no".to_owned()))
            .unwrap();
        assert_eq!(
            collector.finish().unwrap_err().code(),
            InvalidCode::Truncated
        );
    }

    #[test]
    fn a_repeated_line_is_a_loop() {
        let mut collector = StreamCollector::new();
        let mut refused = None;
        for _ in 0..MAX_LINE_REPEATS + 2 {
            if let Err(error) = collector.take(StreamEvent::Text("thinking...\n".to_owned())) {
                refused = Some(error);
                break;
            }
        }
        assert_eq!(refused.expect("it should loop").code(), InvalidCode::Loop);
    }

    #[test]
    fn a_repeated_segment_without_a_line_break_is_a_loop() {
        let mut detector = LoopDetector::new();
        let segment = "x".repeat(SEGMENT_CHARS / 2) + &"y".repeat(SEGMENT_CHARS / 2);
        let mut refused = None;
        for _ in 0..MAX_SEGMENT_REPEATS + 3 {
            if let Err(error) = detector.observe(&segment) {
                refused = Some(error);
                break;
            }
        }
        assert_eq!(refused.expect("it should loop").code(), InvalidCode::Loop);
    }

    #[test]
    fn an_answer_that_never_stops_is_cut_off() {
        let mut detector = LoopDetector::new();
        let mut refused = None;
        // Text that never repeats, so only the cap can stop it.
        for n in 0..OUTPUT_TOKENS_MAX {
            if let Err(error) = detector.observe(&format!("{n} unique words here\n")) {
                refused = Some(error);
                break;
            }
        }
        assert_eq!(
            refused.expect("the cap should stop it").code(),
            InvalidCode::Loop
        );
    }

    #[test]
    fn ordinary_repetition_inside_an_answer_is_not_a_loop() {
        let mut collector = StreamCollector::new();
        for chunk in [
            "{\"action\":\"propose_slot\",",
            "\"slot\":\"text\",",
            "\"candidate\":\"cand.one\",",
            "\"why\":\"it fits, it is fast, it is small\"}",
        ] {
            collector.take(StreamEvent::Text(chunk.to_owned())).unwrap();
        }
        collector.take(StreamEvent::Done).unwrap();
        assert!(collector.finish().is_ok());
    }
}
