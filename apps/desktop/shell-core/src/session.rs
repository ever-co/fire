// SPDX-License-Identifier: Apache-2.0
//! The shell's own session: it reads, and only reads (spec F16, D-F16-6, W5).
//!
//! For the tray and the notifications the shell needs `Status` and the stream while no window
//! is open. It opens a session the way the page does — a launch token from `fire open`,
//! presented at `POST /fire/v1/sessions` — holds the session token in memory only, reads
//! `GET /fire/v1/status` when the stream says `hello`, and holds `GET /fire/v1/events`. A `401`
//! ends the session: the shell opens one more, and if that is refused too, asks the service.
//! The client names those three routes and no other; a test reads this file for any other.

use std::time::Duration;

use fire_net::loopback::{self, BodyRead, LoopbackLimits, LoopbackMethod, LoopbackRequest};
use serde::Deserialize;

use crate::documents::{Event, StatusView};
use crate::stream::{Decoder, Frame, LIFETIME_REACHED};

/// The three routes of the shell's client (W5).
pub mod routes {
    /// Opens a session for a launch token.
    pub const SESSIONS: &str = "/fire/v1/sessions";
    /// The status.
    pub const STATUS: &str = "/fire/v1/status";
    /// The event stream.
    pub const EVENTS: &str = "/fire/v1/events";
}

/// Why a request of the session got no document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// `401`: the token is not taken (any more).
    Unauthorised,
    /// Nothing answered, or the connection failed.
    Unreachable,
    /// Another answer.
    Other(u16),
}

/// How a held stream ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// It lived its time (`: lifetime reached`): open another.
    Lifetime,
    /// It ended otherwise, or the listener asked it to stop.
    Closed,
}

/// The local API as the shell reaches it: the three routes and nothing else.
pub trait Api: Send + Sync {
    /// `POST /fire/v1/sessions` with a launch token: the session token.
    fn open_session(&self, port: u16, launch: &str) -> Result<String, Failure>;
    /// `GET /fire/v1/status` with the session.
    fn status(&self, port: u16, session: &str) -> Result<StatusView, Failure>;
    /// `GET /fire/v1/events` with the session, each event handed to `each` until it returns
    /// `false` or the stream ends.
    fn events(
        &self,
        port: u16,
        session: &str,
        each: &mut dyn FnMut(Event) -> bool,
    ) -> Result<Ended, Failure>;
}

/// What the watcher tells the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// The status, newly read or carried by an event.
    Status(StatusView),
    /// An event, for the notifications.
    Event(Event),
}

/// How the watching ended, and what the shell does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The shell asked it to stop.
    Stopped,
    /// The stream ended, or nothing answers: the shell asks `fire service status` (D-F16-4).
    AskService,
}

/// The session's token, in memory only. Its debug print shows nothing of it.
struct Token(String);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token([redacted])")
    }
}

/// Watches one server for the tray and the notifications. `launch` mints a launch token for it
/// (a second `fire open --no-browser --json`); `tell` is handed every update and returns `false`
/// to stop.
pub fn watch(
    api: &dyn Api,
    port: u16,
    launch: &mut dyn FnMut() -> Option<String>,
    tell: &mut dyn FnMut(Update) -> bool,
) -> Outcome {
    // One more session after a `401`, and then the service is asked.
    let mut refused = 0;
    loop {
        let Some(launched) = launch() else {
            return Outcome::AskService;
        };
        let token = match api.open_session(port, &launched) {
            Ok(token) => Token(token),
            Err(Failure::Unauthorised) if refused == 0 => {
                refused += 1;
                continue;
            }
            Err(_) => return Outcome::AskService,
        };
        drop(launched);
        let mut stop = false;
        let mut unauthorised = false;
        let held = api.events(port, &token.0, &mut |event| {
            let carry_on = match &event {
                Event::Hello(_) | Event::Setup(_) | Event::Operation => {
                    match api.status(port, &token.0) {
                        Ok(status) => tell(Update::Status(status)),
                        Err(Failure::Unauthorised) => {
                            unauthorised = true;
                            return false;
                        }
                        Err(_) => true,
                    }
                }
                Event::Status(status) => tell(Update::Status(status.clone())),
                Event::Run(_) | Event::Other(_) => true,
            };
            let carry_on =
                carry_on && (matches!(event, Event::Hello(_)) || tell(Update::Event(event)));
            stop = !carry_on;
            carry_on
        });
        if stop {
            return Outcome::Stopped;
        }
        match held {
            Ok(Ended::Lifetime) => {
                refused = 0;
            }
            Err(Failure::Unauthorised) => {
                refused += 1;
                if refused > 1 {
                    return Outcome::AskService;
                }
            }
            _ if unauthorised => {
                refused += 1;
                if refused > 1 {
                    return Outcome::AskService;
                }
            }
            Ok(Ended::Closed) | Err(_) => return Outcome::AskService,
        }
    }
}

/// The real client: `fire_net::loopback`, the standard library's socket (D-F16-1).
#[derive(Debug, Clone, Copy, Default)]
pub struct Loopback;

const LIMITS: LoopbackLimits = LoopbackLimits {
    connect: Duration::from_secs(2),
    total: Duration::from_secs(10),
    body_bytes: 1024 * 1024,
};

/// How long one read of the stream waits before it looks again.
const READ_WAIT: Duration = Duration::from_secs(1);
/// How long the stream may be silent: three heartbeats of the longest the server states.
const SILENT: Duration = Duration::from_mins(3);

fn failure(status: u16) -> Failure {
    if status == 401 {
        Failure::Unauthorised
    } else {
        Failure::Other(status)
    }
}

#[derive(Deserialize)]
struct SessionDocument {
    session_token: String,
}

impl Api for Loopback {
    fn open_session(&self, port: u16, launch: &str) -> Result<String, Failure> {
        let request = LoopbackRequest {
            method: LoopbackMethod::Post,
            path: routes::SESSIONS,
            bearer: Some(launch),
            content_type: None,
            accept: Some("application/json"),
            body: &[],
        };
        let answer = loopback::ask(port, &request, &LIMITS).map_err(|_| Failure::Unreachable)?;
        if answer.status != 201 {
            return Err(failure(answer.status));
        }
        serde_json::from_slice::<SessionDocument>(&answer.body)
            .map(|document| document.session_token)
            .map_err(|_| Failure::Other(answer.status))
    }

    fn status(&self, port: u16, session: &str) -> Result<StatusView, Failure> {
        let request = LoopbackRequest {
            method: LoopbackMethod::Get,
            path: routes::STATUS,
            bearer: Some(session),
            content_type: None,
            accept: Some("application/json"),
            body: &[],
        };
        let answer = loopback::ask(port, &request, &LIMITS).map_err(|_| Failure::Unreachable)?;
        if answer.status != 200 {
            return Err(failure(answer.status));
        }
        serde_json::from_slice(&answer.body).map_err(|_| Failure::Other(answer.status))
    }

    fn events(
        &self,
        port: u16,
        session: &str,
        each: &mut dyn FnMut(Event) -> bool,
    ) -> Result<Ended, Failure> {
        let request = LoopbackRequest {
            method: LoopbackMethod::Get,
            path: routes::EVENTS,
            bearer: Some(session),
            content_type: None,
            accept: Some("text/event-stream"),
            body: &[],
        };
        let mut exchange = loopback::begin(port, &request, LIMITS.connect, LIMITS.total)
            .map_err(|_| Failure::Unreachable)?;
        let head = exchange
            .head(LIMITS.total)
            .map_err(|_| Failure::Unreachable)?
            .ok_or(Failure::Unreachable)?;
        if head.status != 200 {
            return Err(failure(head.status));
        }
        let mut decoder = Decoder::new();
        let mut buffer = [0_u8; 8192];
        let mut lifetime = false;
        let mut silent = Duration::ZERO;
        loop {
            match exchange.read(&mut buffer, READ_WAIT) {
                Ok(BodyRead::Bytes(n)) => {
                    silent = Duration::ZERO;
                    for frame in decoder.feed(&buffer[..n]) {
                        match frame {
                            Frame::Comment(text) => lifetime |= text == LIFETIME_REACHED,
                            Frame::Event { event, data } => {
                                if !each(Event::read(&event, &data)) {
                                    return Ok(Ended::Closed);
                                }
                            }
                        }
                    }
                }
                Ok(BodyRead::NotYet) => {
                    silent += READ_WAIT;
                    if silent >= SILENT {
                        return Ok(Ended::Closed);
                    }
                }
                Ok(BodyRead::End) => {
                    return Ok(if lifetime {
                        Ended::Lifetime
                    } else {
                        Ended::Closed
                    });
                }
                Err(_) => return Ok(Ended::Closed),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Mutex;

    use super::*;
    use crate::documents::SetupView;

    /// One scripted stream: its events, and how it ends.
    type Stream = (Vec<Event>, Result<Ended, Failure>);

    /// An `Api` that answers from a script and writes down every request.
    struct Scripted {
        asked: Mutex<Vec<String>>,
        sessions: Mutex<Vec<Result<String, Failure>>>,
        streams: Mutex<Vec<Stream>>,
    }

    impl Api for Scripted {
        fn open_session(&self, _port: u16, launch: &str) -> Result<String, Failure> {
            self.asked
                .lock()
                .unwrap()
                .push(format!("POST {} {launch}", routes::SESSIONS));
            self.sessions.lock().unwrap().remove(0)
        }
        fn status(&self, _port: u16, session: &str) -> Result<StatusView, Failure> {
            self.asked
                .lock()
                .unwrap()
                .push(format!("GET {} {session}", routes::STATUS));
            Ok(status("ready"))
        }
        fn events(
            &self,
            _port: u16,
            session: &str,
            each: &mut dyn FnMut(Event) -> bool,
        ) -> Result<Ended, Failure> {
            self.asked
                .lock()
                .unwrap()
                .push(format!("GET {} {session}", routes::EVENTS));
            let (events, end) = self.streams.lock().unwrap().remove(0);
            for event in events {
                if !each(event) {
                    return Ok(Ended::Closed);
                }
            }
            end
        }
    }

    fn status(state: &str) -> StatusView {
        StatusView {
            state: state.to_owned(),
            version: "0.1.0".to_owned(),
            server_id: None,
            setup: None,
        }
    }

    fn hello() -> Event {
        Event::Hello(crate::documents::HelloView {
            heartbeat_s: 15,
            lifetime_s: 3600,
        })
    }

    #[test]
    fn the_session_reads_status_at_hello_and_follows_its_events() {
        let api = Scripted {
            asked: Mutex::default(),
            sessions: Mutex::new(vec![Ok("ses_1".to_owned())]),
            streams: Mutex::new(vec![(
                vec![
                    hello(),
                    Event::Setup(SetupView::default()),
                    Event::Status(status("tuning")),
                    Event::Operation,
                ],
                Ok(Ended::Closed),
            )]),
        };
        let mut launches = 0;
        let mut told = Vec::new();
        let outcome = watch(
            &api,
            3473,
            &mut || {
                launches += 1;
                Some(format!("lch_{launches}"))
            },
            &mut |update| {
                told.push(update);
                true
            },
        );
        assert_eq!(outcome, Outcome::AskService);
        assert_eq!(launches, 1);
        assert_eq!(
            *api.asked.lock().unwrap(),
            [
                "POST /fire/v1/sessions lch_1",
                "GET /fire/v1/events ses_1",
                "GET /fire/v1/status ses_1",
                "GET /fire/v1/status ses_1",
                "GET /fire/v1/status ses_1",
            ]
        );
        let states: Vec<_> = told
            .iter()
            .filter_map(|update| match update {
                Update::Status(status) => Some(status.state.as_str()),
                Update::Event(_) => None,
            })
            .collect();
        assert_eq!(states, ["ready", "ready", "tuning", "ready"]);
    }

    #[test]
    fn a_401_opens_one_more_session_then_asks_the_service() {
        let api = Scripted {
            asked: Mutex::default(),
            sessions: Mutex::new(vec![Err(Failure::Unauthorised), Err(Failure::Unauthorised)]),
            streams: Mutex::new(Vec::new()),
        };
        let mut launches = 0;
        let outcome = watch(
            &api,
            3473,
            &mut || {
                launches += 1;
                Some(format!("lch_{launches}"))
            },
            &mut |_| true,
        );
        assert_eq!(outcome, Outcome::AskService);
        assert_eq!(launches, 2);

        // A stream refused with `401` once is opened again with a new session; twice, the service is asked.
        let held = Scripted {
            asked: Mutex::default(),
            sessions: Mutex::new(vec![Ok("ses_1".to_owned()), Ok("ses_2".to_owned())]),
            streams: Mutex::new(vec![
                (vec![], Err(Failure::Unauthorised)),
                (vec![], Err(Failure::Unauthorised)),
            ]),
        };
        let mut launches = 0;
        assert_eq!(
            watch(
                &held,
                3473,
                &mut || {
                    launches += 1;
                    Some(format!("lch_{launches}"))
                },
                &mut |_| true
            ),
            Outcome::AskService
        );
        assert_eq!(launches, 2);
    }

    #[test]
    fn a_stream_that_lived_its_time_is_opened_again_and_a_stop_stops() {
        let api = Scripted {
            asked: Mutex::default(),
            sessions: Mutex::new(vec![Ok("ses_1".to_owned()), Ok("ses_2".to_owned())]),
            streams: Mutex::new(vec![
                (vec![hello()], Ok(Ended::Lifetime)),
                (vec![hello()], Ok(Ended::Closed)),
            ]),
        };
        let mut seen = 0;
        let outcome = watch(&api, 3473, &mut || Some("lch".to_owned()), &mut |_| {
            seen += 1;
            seen < 2
        });
        assert_eq!(outcome, Outcome::Stopped);
    }

    #[test]
    fn the_real_client_reads_status_and_the_stream_from_a_loopback_server() {
        use fire_net::test_support::{Route, Server};
        let server = Server::start();
        server.route(
            routes::STATUS,
            Route {
                body: br#"{"state":"ready","version":"0.1.0","server_id":"srv_01JD3W5N8Q0000000000000001","api_features":[]}"#.to_vec(),
                ..Route::default()
            },
        );
        server.route(
            routes::EVENTS,
            Route {
                body: b"event: hello\ndata: {\"api_version\":\"v1\",\"heartbeat_s\":15,\"lifetime_s\":3600}\n\n: lifetime reached\n".to_vec(),
                no_length: true,
                ..Route::default()
            },
        );
        let status = Loopback.status(server.port(), "ses_1").unwrap();
        assert_eq!(
            status.server_id.as_deref(),
            Some("srv_01JD3W5N8Q0000000000000001")
        );
        let mut events = Vec::new();
        let ended = Loopback
            .events(server.port(), "ses_1", &mut |event| {
                events.push(event);
                true
            })
            .unwrap();
        assert_eq!(ended, Ended::Lifetime);
        assert!(matches!(events[..], [Event::Hello(_)]));
        server.route(
            routes::SESSIONS,
            Route {
                status: Some(401),
                ..Route::default()
            },
        );
        assert_eq!(
            Loopback.open_session(server.port(), "lch"),
            Err(Failure::Unauthorised)
        );
        let paths: Vec<_> = server.seen().into_iter().map(|seen| seen.path).collect();
        assert_eq!(paths, [routes::STATUS, routes::EVENTS, routes::SESSIONS]);
    }

    #[test]
    fn the_client_names_three_routes_and_two_methods() {
        let source = include_str!("session.rs");
        let code = source.split("#[cfg(test)]").next().unwrap();
        let routes: Vec<&str> = code
            .match_indices("\"/")
            .map(|(at, _)| code[at + 1..].split('"').next().unwrap())
            .collect();
        assert_eq!(
            routes,
            ["/fire/v1/sessions", "/fire/v1/status", "/fire/v1/events"]
        );
        let methods: Vec<&str> = code
            .match_indices("LoopbackMethod::")
            .map(|(at, _)| {
                code[at + "LoopbackMethod::".len()..]
                    .split(|c: char| !c.is_alphanumeric())
                    .next()
                    .unwrap()
            })
            .collect();
        assert_eq!(methods, ["Post", "Get", "Get"]);
    }
}
