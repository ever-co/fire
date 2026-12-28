// SPDX-License-Identifier: Apache-2.0
//! The event stream: its framing, its first event and its limits (spec F12, D-F12-18).
//!
//! `GET /fire/v1/events` is a server-sent event stream. This module owns how an event is put on
//! the wire and how long a stream may live; it owns **one** event, [`Hello`], which says that
//! the stream is open. What a run does is F09's to say: its events are published here by the
//! crate that defines them and are carried unchanged.
//!
//! # The frame
//!
//! ```text
//! id: 7
//! event: some_event
//! data: {"one":"JSON document on one line"}
//!
//! ```
//!
//! `id` counts from 1 for one server process. A line that starts with `:` is a comment: the
//! server sends one after a silence, so that a reader can tell a quiet stream from a dead one,
//! and one before it ends a stream that has lived its time. `hello` carries no `id`, so it never
//! moves a reader's place in the stream.
//!
//! # The limits
//!
//! A stream holds a connection for as long as it is open, so streams have a cap of their own
//! (smaller than the connection cap), a lifetime after which the server ends them, and a write
//! deadline that drops a reader that stopped reading. A reader that falls a whole queue behind
//! is dropped too, rather than made the reason other readers wait.

use std::io::Write;
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::documents::API_VERSION;
use crate::http::response::stream_head;
use crate::limits::Limits;
use crate::tail::Tail;

/// The name of the first event of every stream.
pub const HELLO: &str = "hello";

/// The attachment to a controller changed (spec F19, D-F19-8): attach, change, rotation (the
/// view says the revision and nothing about the token), detach. The data is the public view.
pub const ATTACHMENT: &str = "attachment";
/// The name of the event a `Host` publishes each time an operation's state or progress changes
/// (D-F12-64). Its data is the `Operation`.
pub const OPERATION: &str = "operation";
/// The name of the event a `Host` publishes each time what the page may do changes (D-F12-64).
/// Its data is `Status.setup`.
pub const SETUP: &str = "setup";
/// The name of the event the command running the server publishes after each sampling tick
/// (spec F18, D-F18-23, `AR-F18-F14-3`). Its data is the `Sample`.
pub const SAMPLE: &str = "sample";

/// The whole status, each time it says something new (spec F14, `AR-F12-F14-3`).
pub const STATUS: &str = "status";

/// The whole services document, each time an instance's state, restarts or last exit change
/// (spec F14, `AR-F12-F14-3`).
pub const SERVICES: &str = "services";
/// The comment sent after a silence.
const KEEP_ALIVE: &[u8] = b": keep-alive\n\n";
/// The comment sent before the server ends a stream that has lived its time.
const LIFETIME_REACHED: &[u8] = b": lifetime reached\n\n";
/// Frames one reader may be behind by before it is dropped.
const QUEUE: usize = 256;

/// The data of the `hello` event: the stream is open and authenticated, and this is how it
/// behaves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Hello {
    /// The version of the control plane: `v1`.
    pub api_version: String,
    /// After how many seconds of silence a comment line is sent.
    pub heartbeat_s: u64,
    /// After how many seconds the server ends the stream; the reader then connects again.
    pub lifetime_s: u64,
}

impl Hello {
    fn of(limits: &Limits) -> Self {
        Self {
            api_version: API_VERSION.to_owned(),
            heartbeat_s: limits.heartbeat.as_secs(),
            lifetime_s: limits.stream_lifetime.as_secs(),
        }
    }
}

/// One encoded frame, shared between the readers it is sent to.
type Frame = Arc<[u8]>;

/// Encodes one event. `None` when the name could not be an event name.
///
/// The name is held to lower-case letters, digits, `.`, `_` and `-`, and the data is one JSON
/// document, which `serde_json` writes without a line break — so neither can end a line early
/// and start a frame of its own.
fn frame(id: Option<u64>, event: &str, data: &impl Serialize) -> Option<Vec<u8>> {
    let named = !event.is_empty()
        && event.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        });
    if !named {
        return None;
    }
    let data = serde_json::to_string(data).ok()?;
    let mut text = String::with_capacity(data.len() + event.len() + 32);
    if let Some(id) = id {
        text.push_str("id: ");
        text.push_str(&id.to_string());
        text.push('\n');
    }
    text.push_str("event: ");
    text.push_str(event);
    text.push_str("\ndata: ");
    text.push_str(&data);
    text.push_str("\n\n");
    Some(text.into_bytes())
}

/// Where events are published, and what every open stream reads from.
///
/// Cheap to clone: every clone publishes to the same streams.
#[derive(Clone, Default)]
pub struct Events {
    bus: Arc<Bus>,
}

#[derive(Default)]
struct Bus {
    last_id: AtomicU64,
    readers: Mutex<Vec<SyncSender<Frame>>>,
    /// The runs' journals, read for their events (D-F12-28): by the server's own thread, and
    /// before every event a run carried in this process publishes itself (D-F12-64), so that such
    /// an event never reaches a stream before the lines it follows.
    journals: Mutex<Option<(PathBuf, Tail)>>,
}

impl std::fmt::Debug for Events {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Events")
            .field("last_id", &self.bus.last_id.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl Events {
    /// Sends one event to every open stream and returns its id.
    ///
    /// `None` when `event` could not be an event name or `data` could not be written as JSON;
    /// nothing is sent then. The caller defines the event: this crate carries it and adds the id.
    pub fn publish(&self, event: &str, data: &impl Serialize) -> Option<u64> {
        let mut readers = self.readers();
        // The id is taken under the lock, so frames reach every reader in the order of their ids.
        let id = self.bus.last_id.load(Ordering::Relaxed) + 1;
        let frame: Frame = frame(Some(id), event, data)?.into();
        self.bus.last_id.store(id, Ordering::Relaxed);
        // A reader whose queue is full, or who has gone, is dropped: its stream ends and it
        // connects again, rather than every other reader waiting for it.
        readers.retain(|reader| match reader.try_send(Arc::clone(&frame)) {
            Ok(()) => true,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
        });
        Some(id)
    }

    /// Publishes a reading that is only worth having live (spec F18, D-F18-39: `sample`): a
    /// frame with no `id`, like `hello`, so it never moves a reader's place in the stream and a
    /// reader that connects again is not sent readings that are stale.
    pub fn publish_live(&self, event: &str, data: &impl Serialize) -> bool {
        let mut readers = self.readers();
        let Some(frame) = frame(None, event, data) else {
            return false;
        };
        let frame: Frame = frame.into();
        readers.retain(|reader| match reader.try_send(Arc::clone(&frame)) {
            Ok(()) => true,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
        });
        true
    }

    /// Publishes an operation's new state or progress (D-F12-64), after the journal lines
    /// written before it.
    pub fn operation(&self, operation: &crate::host::Operation) -> Option<u64> {
        self.after_the_journals(OPERATION, operation)
    }

    /// Publishes what the page may do now (D-F12-64), its offers in their fixed order, after the
    /// journal lines that led to it: a reader that sees the page may plan again has seen how the
    /// run it carried ended.
    pub fn setup(&self, setup: &crate::host::SetupState) -> Option<u64> {
        self.after_the_journals(SETUP, &setup.clone().in_order())
    }

    /// Publishes an event of a run that reads no journal line — `progress` (D-F12-64) — after
    /// every line already written to the runs' journals, so that a reader sees it after the line
    /// of the action it is about. The `Host` of `fire serve` publishes the runs it carries this
    /// way.
    pub fn run_event(&self, event: &fire_types::RunEvent) -> Option<u64> {
        self.after_the_journals(event.what.name(), event)
    }

    /// Publishes one event after every journal line already written.
    fn after_the_journals(&self, event: &str, data: &impl Serialize) -> Option<u64> {
        let mut journals = self.journals();
        if let Some((root, tail)) = journals.as_mut() {
            tail.publish_new(root, self);
        }
        self.publish(event, data)
    }

    /// Starts reading the journals of `root` from where they end now.
    pub(crate) fn follow(&self, root: &Path) {
        *self.journals() = Some((root.to_path_buf(), Tail::at_the_end(root)));
    }

    /// Publishes the event of every journal line written since the last look.
    pub(crate) fn publish_journals(&self) {
        let mut journals = self.journals();
        if let Some((root, tail)) = journals.as_mut() {
            tail.publish_new(root, self);
        }
    }

    fn journals(&self) -> std::sync::MutexGuard<'_, Option<(PathBuf, Tail)>> {
        self.bus
            .journals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A new reader, which receives every event published from now on.
    fn subscribe(&self) -> Receiver<Frame> {
        let (sender, receiver) = sync_channel(QUEUE);
        self.readers().push(sender);
        receiver
    }

    /// Ends every open stream. Used when the server stops.
    pub(crate) fn close(&self) {
        self.readers().clear();
    }

    fn readers(&self) -> std::sync::MutexGuard<'_, Vec<SyncSender<Frame>>> {
        self.bus
            .readers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Serves one stream on `stream` until its reader goes, its lifetime ends or the server stops.
pub(crate) fn serve(stream: &mut TcpStream, limits: &Limits, events: &Events) {
    let opened = Instant::now();
    let ends = opened + limits.stream_lifetime;
    // Subscribed before the first byte is written, so nothing published after `hello` is missed.
    let receiver = events.subscribe();
    let _ = stream.set_write_timeout(Some(limits.write_deadline));

    let mut head = stream_head();
    if let Some(hello) = frame(None, HELLO, &Hello::of(limits)) {
        head.extend_from_slice(&hello);
    }
    if write(stream, &head).is_err() {
        return;
    }

    loop {
        let remaining = ends.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            let _ = write(stream, LIFETIME_REACHED);
            break;
        }
        match receiver.recv_timeout(remaining.min(limits.heartbeat)) {
            Ok(frame) => {
                if write(stream, &frame).is_err() {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                // Either the silence was long enough for a heartbeat, or the lifetime is over,
                // which the top of the loop says.
                if Instant::now() < ends && write(stream, KEEP_ALIVE).is_err() {
                    break;
                }
            }
            // The server is stopping, or this reader fell a whole queue behind.
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

fn write(stream: &mut TcpStream, bytes: &[u8]) -> std::io::Result<()> {
    stream.write_all(bytes)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text(bytes: &[u8]) -> &str {
        std::str::from_utf8(bytes).unwrap()
    }

    #[test]
    fn a_frame_is_id_event_data_and_a_blank_line() {
        let bytes = frame(Some(7), "run.step", &json!({"a": "b"})).unwrap();
        assert_eq!(
            text(&bytes),
            "id: 7\nevent: run.step\ndata: {\"a\":\"b\"}\n\n"
        );
    }

    #[test]
    fn hello_has_no_id_and_says_how_the_stream_behaves() {
        let bytes = frame(None, HELLO, &Hello::of(&Limits::default())).unwrap();
        assert_eq!(
            text(&bytes),
            "event: hello\ndata: {\"api_version\":\"v1\",\"heartbeat_s\":15,\"lifetime_s\":900}\n\n"
        );
    }

    #[test]
    fn data_with_a_line_break_in_it_stays_on_one_line() {
        let bytes = frame(
            Some(1),
            "note",
            &json!({"text": "one\ntwo\r\n\nevent: forged"}),
        )
        .unwrap();
        let text = text(&bytes);
        // Exactly the three lines of a frame and the blank line that ends it.
        assert_eq!(text.matches('\n').count(), 4);
        assert_eq!(text.matches("event: ").count(), 2);
        assert!(text.contains("\\n\\nevent: forged"));
        assert!(text.ends_with("\n\n"));
    }

    #[test]
    fn a_name_that_could_break_a_frame_is_not_an_event_name() {
        for name in [
            "",
            "two words",
            "line\nbreak",
            "Upper",
            "colon:name",
            "data: x",
        ] {
            assert!(frame(Some(1), name, &json!({})).is_none(), "{name:?}");
        }
        for name in ["hello", "run.step_done", "kb-sync", "a1"] {
            assert!(frame(Some(1), name, &json!({})).is_some(), "{name:?}");
        }
    }

    #[test]
    fn ids_count_from_one_and_every_reader_gets_every_event_in_order() {
        let events = Events::default();
        let first = events.subscribe();
        let second = events.subscribe();
        assert_eq!(events.publish("one", &json!(1)), Some(1));
        assert_eq!(events.publish("two", &json!(2)), Some(2));
        // A refused name takes no id.
        assert_eq!(events.publish("Not A Name", &json!(0)), None);
        assert_eq!(events.publish("three", &json!(3)), Some(3));
        for reader in [first, second] {
            let got: Vec<String> = reader
                .try_iter()
                .map(|frame| text(&frame).to_owned())
                .collect();
            assert_eq!(got.len(), 3);
            assert!(got[0].starts_with("id: 1\nevent: one\n"));
            assert!(got[1].starts_with("id: 2\nevent: two\n"));
            assert!(got[2].starts_with("id: 3\nevent: three\n"));
        }
    }

    #[test]
    fn a_reader_that_falls_a_queue_behind_is_dropped_and_the_others_are_not() {
        let events = Events::default();
        let slow = events.subscribe();
        for n in 0..QUEUE {
            assert!(events.publish("tick", &json!(n)).is_some());
        }
        let quick = events.subscribe();
        // The slow reader's queue is full: this event drops it and reaches the quick one.
        assert!(events.publish("tick", &json!("last")).is_some());
        assert_eq!(quick.try_iter().count(), 1);
        assert_eq!(slow.try_iter().count(), QUEUE);
        // Dropped: nothing more arrives, and the channel says it is closed.
        assert!(events.publish("tick", &json!("after")).is_some());
        assert!(matches!(
            slow.recv_timeout(std::time::Duration::from_millis(10)),
            Err(RecvTimeoutError::Disconnected)
        ));
    }

    #[test]
    fn closing_ends_every_reader() {
        let events = Events::default();
        let reader = events.subscribe();
        events.close();
        assert!(matches!(
            reader.recv_timeout(std::time::Duration::from_millis(10)),
            Err(RecvTimeoutError::Disconnected)
        ));
    }
}
