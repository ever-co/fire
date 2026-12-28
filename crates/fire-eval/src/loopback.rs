// SPDX-License-Identifier: Apache-2.0
//! The way a real local brain is reached while it is evaluated (spec F09, D-F09-135).
//!
//! `fire-brain` speaks to a sidecar through its [`Transport`] trait and links no socket of its
//! own. The evaluation of a real brain needs one, and only one: to the loopback port of the
//! sidecar the evaluation itself started. [`Loopback`] is that transport. It takes an address
//! `http://127.0.0.1:<port>/…` and refuses every other — another host, another scheme, a name to
//! resolve — before anything is opened, and it speaks through `fire-net`'s loopback client,
//! which has no TLS stack and follows no redirect.
//!
//! The gate test (`tests/gate.rs`) does not use it: the stand-in and the brain with no model
//! answer in memory, and that gate opens no socket.

use std::time::{Duration, Instant};

use fire_brain::transport::{
    Body, HttpRequest, HttpResponse, Transport, TransportError, TransportFuture,
};
use fire_net::loopback::{self, LoopbackError, LoopbackLimits, LoopbackMethod, LoopbackRequest};

/// The most of an answer that is read: a planning answer is one small JSON document.
const ANSWER_BYTES: usize = 4 << 20;
/// How long the connection to a sidecar that is up may take to open.
const CONNECT: Duration = Duration::from_secs(5);

/// Wait for a sidecar that opens its listener before it finishes loading the model.
/// Only a local path is accepted. No scored request is used to warm up the model.
pub fn wait_for_http(
    port: u16,
    path: &str,
    budget: Duration,
    mut running: impl FnMut() -> bool,
) -> Result<(), String> {
    if !path.starts_with('/')
        || path.starts_with("//")
        || !path
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"/_-.".contains(&c))
    {
        return Err("--ready-path needs a local HTTP path without a query".to_owned());
    }
    let request = LoopbackRequest {
        method: LoopbackMethod::Get,
        path,
        bearer: None,
        content_type: None,
        accept: None,
        body: &[],
    };
    let start = Instant::now();
    while running() {
        let left = budget.saturating_sub(start.elapsed());
        if left.is_zero() {
            return Err("the sidecar did not become ready in time".to_owned());
        }
        let limits = LoopbackLimits {
            connect: left.min(Duration::from_millis(250)),
            total: left.min(Duration::from_secs(2)),
            body_bytes: 16 << 10,
        };
        match loopback::ask(port, &request, &limits) {
            Ok(answer) if answer.status == 200 => {
                if running() {
                    return Ok(());
                }
                break;
            }
            Ok(answer) if answer.status == 503 => {}
            Err(LoopbackError::Refused | LoopbackError::TimedOut | LoopbackError::Closed) => {}
            Ok(answer) => {
                return Err(format!(
                    "the readiness check returned HTTP {}",
                    answer.status
                ));
            }
            Err(error) => return Err(format!("the readiness check failed: {error}")),
        }
        std::thread::sleep(Duration::from_millis(150).min(budget.saturating_sub(start.elapsed())));
    }
    Err("the sidecar exited before it became ready".to_owned())
}

/// A transport to programs on the loopback address, and to nothing else.
#[derive(Debug, Clone, Copy, Default)]
pub struct Loopback {
    /// The deadline of every exchange, in place of the one the call carries. `None`: the
    /// call's own (D-F09-136).
    deadline: Option<Duration>,
}

impl Loopback {
    /// A transport that keeps each call's own deadline.
    pub const fn new() -> Self {
        Self { deadline: None }
    }

    /// The same transport, giving every exchange this deadline instead of the call's.
    #[must_use]
    pub const fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = Some(deadline);
        self
    }

    /// The deadline an exchange of `request` gets.
    pub fn deadline_of(&self, request: &HttpRequest) -> Duration {
        self.deadline.unwrap_or(request.deadline)
    }
}

/// The port and the path of an address on the loopback interface; `None` for any other.
pub fn loopback_address(url: &str) -> Option<(u16, &str)> {
    let rest = url.strip_prefix("http://127.0.0.1:")?;
    let (port, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let port: u16 = port.parse().ok()?;
    (port != 0).then_some((port, path))
}

/// The payloads of a body of server-sent events, in order: each `data:` line's value.
fn events(body: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(body)
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|payload| payload.trim().to_owned())
        .filter(|payload| !payload.is_empty())
        .collect()
}

fn exchange(transport: Loopback, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
    let Some((port, path)) = loopback_address(&request.url) else {
        return Err(TransportError::Unreachable(
            "only an address on 127.0.0.1 is reached while a brain is evaluated".to_owned(),
        ));
    };
    let method = match request.method.as_str() {
        "GET" => LoopbackMethod::Get,
        "POST" => LoopbackMethod::Post,
        "HEAD" => LoopbackMethod::Head,
        "DELETE" => LoopbackMethod::Delete,
        other => {
            return Err(TransportError::Unreachable(format!(
                "the method {other} is not one the loopback client sends"
            )));
        }
    };
    let asked = LoopbackRequest {
        method,
        path,
        bearer: None,
        content_type: request.header("content-type"),
        accept: request.header("accept"),
        body: request.body.as_deref().unwrap_or_default(),
    };
    let limits = LoopbackLimits {
        connect: CONNECT,
        total: transport.deadline_of(request),
        body_bytes: ANSWER_BYTES,
    };
    let answer = loopback::ask(port, &asked, &limits).map_err(|error| match error {
        LoopbackError::TimedOut => TransportError::Timeout,
        LoopbackError::Closed => TransportError::Closed,
        other => TransportError::Unreachable(other.to_string()),
    })?;
    let body = if request.stream {
        Body::Events(events(&answer.body))
    } else {
        Body::Bytes(answer.body)
    };
    Ok(HttpResponse::new(answer.status, body))
}

impl Transport for Loopback {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        let transport = *self;
        Box::pin(async move { exchange(transport, &request) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readiness_refuses_addresses_and_stops_on_exit_or_timeout() {
        for path in [
            "http://elsewhere",
            "//elsewhere",
            "/a?b",
            "/a\r\nX: y",
            "relative",
        ] {
            assert!(
                wait_for_http(1, path, Duration::ZERO, || false)
                    .unwrap_err()
                    .contains("--ready-path")
            );
        }
        assert!(
            wait_for_http(1, "/ready", Duration::ZERO, || false)
                .unwrap_err()
                .contains("exited")
        );
        assert!(
            wait_for_http(1, "/ready", Duration::ZERO, || true)
                .unwrap_err()
                .contains("in time")
        );
    }

    #[test]
    fn readiness_waits_through_loading_and_rejects_redirects() -> std::io::Result<()> {
        use std::io::{BufRead as _, BufReader, Write as _};
        use std::net::{Ipv4Addr, TcpListener};
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let server = std::thread::spawn(move || -> std::io::Result<()> {
            for status in ["503 Loading", "200 OK", "302 Found"] {
                let (mut client, _) = listener.accept()?;
                client.set_read_timeout(Some(Duration::from_secs(5)))?;
                let mut lines = BufReader::new(&client).lines();
                let first = lines.next().transpose()?.unwrap_or_default();
                assert!(first.starts_with("GET /ready HTTP/1."));
                for line in lines {
                    if line?.is_empty() {
                        break;
                    }
                }
                write!(
                    client,
                    "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )?;
            }
            Ok(())
        });
        let wait = || wait_for_http(port, "/ready", Duration::from_secs(10), || true);
        assert_eq!(wait(), Ok(()));
        assert!(wait().unwrap_err().contains("302"));
        server
            .join()
            .map_err(|_| std::io::Error::other("readiness responder failed"))?
    }

    #[test]
    fn only_an_address_on_the_loopback_interface_is_taken() {
        assert_eq!(
            loopback_address("http://127.0.0.1:8080/v1/chat/completions"),
            Some((8080, "/v1/chat/completions"))
        );
        assert_eq!(loopback_address("http://127.0.0.1:9"), Some((9, "/")));
        for refused in [
            "https://127.0.0.1:8080/v1",
            "http://localhost:8080/v1",
            "http://127.0.0.1.example:8080/v1",
            "http://127.0.0.1:/v1",
            "http://127.0.0.1:0/v1",
            "http://127.0.0.1:99999/v1",
            "http://127.0.0.1:80@example.com/v1",
            "http://10.0.0.1:8080/v1",
        ] {
            assert_eq!(loopback_address(refused), None, "{refused}");
        }
    }

    #[test]
    fn another_host_is_refused_before_anything_is_opened() {
        let request = HttpRequest::get("https://setup-brain.example/v1/models");
        let refused = fire_brain::block_on(Loopback::new().send(request)).unwrap_err();
        assert!(matches!(refused, TransportError::Unreachable(_)));
    }

    #[test]
    fn the_evaluations_deadline_stands_in_for_the_calls_own() {
        let request = HttpRequest::get("http://127.0.0.1:1/").with_deadline(Duration::from_mins(1));
        assert_eq!(
            Loopback::new().deadline_of(&request),
            Duration::from_mins(1)
        );
        assert_eq!(
            Loopback::new()
                .with_deadline(Duration::from_mins(15))
                .deadline_of(&request),
            Duration::from_mins(15)
        );
    }

    #[test]
    fn a_stream_is_read_as_its_event_payloads() {
        let body = b"data: {\"a\":1}\n\ndata: [DONE]\n\n: comment\n";
        assert_eq!(events(body), ["{\"a\":1}", "[DONE]"]);
    }
}
