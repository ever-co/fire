// SPDX-License-Identifier: Apache-2.0
//! The outbound transport of this binary (spec F07, D-F07-28): `fire-brain`'s [`Transport`] over
//! Fire's one HTTPS client, `fire-net`.
//!
//! The trait was written so no adapter would depend on a client (D-F07-14); this is the join, and
//! it lives in the command line because only the binary links the TLS stack: `fire-brain` and the
//! crates built on it stay free of it, and are still checked for every target without it.
//!
//! The exchange is blocking, as the client is: the future does its work the first time it is
//! polled, which is what `fire_brain::block_on` does at once. A streamed answer is read whole and
//! split into its events, which the same collector consumes either way (D-F07-9).

use std::time::Duration;

use fire_brain::transport::{
    Body, HttpRequest, HttpResponse, Transport, TransportError, TransportFuture,
};
use fire_net::{Exchange, HttpClient, NetError, Timeouts};

use crate::build_info;

/// The most an answer may be: a sign-in document is a few kilobytes, a brain's whole answer a
/// few hundred.
const MOST_BYTES: u64 = 8 * 1024 * 1024;

/// How long the connection, the TLS handshake included, may take.
const CONNECT: Duration = Duration::from_secs(15);

/// Fire's HTTPS client, as the transport of the sign-in and the brains.
#[derive(Debug, Clone)]
pub(crate) struct NetTransport {
    client: HttpClient,
}

impl NetTransport {
    /// A transport over a client that identifies itself as this build of Fire and nothing else
    /// (AGENTS.md rule 6).
    pub(crate) fn for_fire() -> Self {
        Self::over(HttpClient::with_timeouts(
            format!("fire/{}", build_info::VERSION),
            Timeouts {
                connect: CONNECT,
                total: Duration::from_secs(300),
            },
        ))
    }

    /// A transport over `client`.
    pub(crate) const fn over(client: HttpClient) -> Self {
        Self { client }
    }

    fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let answer = self
            .client
            .exchange(&Exchange {
                method: &request.method,
                url: &request.url,
                headers: &request.headers,
                body: request.body.as_deref(),
                max_bytes: MOST_BYTES,
                deadline: request.deadline,
            })
            .map_err(into_transport_error)?;
        let streamed = request.stream
            && answer
                .headers
                .iter()
                .any(|(name, value)| name == "content-type" && value.contains("text/event-stream"));
        let body = if streamed {
            Body::Events(events(&String::from_utf8_lossy(&answer.body)))
        } else {
            Body::Bytes(answer.body)
        };
        Ok(HttpResponse {
            status: answer.status,
            headers: answer.headers,
            body,
        })
    }
}

impl Transport for NetTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        Box::pin(async move { self.exchange(&request) })
    }
}

/// Turns a client error into the transport's. The client's words name the address and what
/// happened, never a header or a body, so they are kept.
fn into_transport_error(error: NetError) -> TransportError {
    match error {
        NetError::Timeout { .. } => TransportError::Timeout,
        other => TransportError::Unreachable(other.to_string()),
    }
}

/// The `data` payloads of a server-sent event stream, in order: one per event, its `data` lines
/// joined by a line break. Events without data, comments and other fields are left out.
pub(crate) fn events(text: &str) -> Vec<String> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.split("\n\n")
        .filter_map(|block| {
            let data: Vec<&str> = block
                .lines()
                .filter_map(|line| line.strip_prefix("data:"))
                .map(|value| value.strip_prefix(' ').unwrap_or(value))
                .collect();
            (!data.is_empty()).then(|| data.join("\n"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_brain::block_on;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{Ipv4Addr, TcpListener};

    /// What a one-shot server saw: the request line, the headers (names lower-cased), the body.
    type Seen = (String, Vec<(String, String)>, Vec<u8>);

    /// A server on the loopback address that answers one request with `answer` and hands back
    /// what it was sent.
    fn one_shot(answer: &'static str) -> (String, std::thread::JoinHandle<Seen>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let serving = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut headers = Vec::new();
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                let header = header.trim_end();
                if header.is_empty() {
                    break;
                }
                let (name, value) = header.split_once(':').unwrap();
                headers.push((name.trim().to_lowercase(), value.trim().to_owned()));
            }
            let length = headers
                .iter()
                .find(|(name, _)| name == "content-length")
                .map_or(0, |(_, value)| value.parse().unwrap());
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let mut stream = stream;
            stream.write_all(answer.as_bytes()).unwrap();
            (line.trim_end().to_owned(), headers, body)
        });
        (address, serving)
    }

    fn transport() -> NetTransport {
        NetTransport::over(HttpClient::plain_loopback("fire-test/0"))
    }

    #[test]
    fn a_form_post_reaches_the_server_and_every_status_comes_back_as_an_answer() {
        let (address, serving) = one_shot(
            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: 33\r\n\
             Connection: close\r\n\r\n{\"error\":\"authorization_pending\"}",
        );
        let request = HttpRequest {
            method: "POST".to_owned(),
            url: format!("{address}/token"),
            headers: vec![(
                "content-type".to_owned(),
                "application/x-www-form-urlencoded".to_owned(),
            )],
            body: Some(b"grant_type=x&client_id=y".to_vec()),
            stream: false,
            deadline: Duration::from_secs(10),
        };
        let answer = block_on(transport().send(request)).unwrap();
        assert_eq!(answer.status, 400, "a refusal is a document, not an error");
        assert!(answer.body.as_text().contains("authorization_pending"));
        assert_eq!(answer.header("content-type"), Some("application/json"));
        let (line, headers, body) = serving.join().unwrap();
        assert_eq!(line, "POST /token HTTP/1.1");
        assert_eq!(body, b"grant_type=x&client_id=y");
        assert!(headers.contains(&(
            "content-type".to_owned(),
            "application/x-www-form-urlencoded".to_owned()
        )));
        assert!(headers.contains(&("user-agent".to_owned(), "fire-test/0".to_owned())));
    }

    #[test]
    fn a_get_carries_its_bearer_and_reads_the_body() {
        let (address, serving) = one_shot(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\
             Connection: close\r\n\r\n{\"sub\":\"1\"}",
        );
        let request = HttpRequest::get(format!("{address}/userinfo"))
            .with_bearer(&fire_state::SecretValue::new("a-token"));
        let answer = block_on(transport().send(request)).unwrap();
        assert_eq!(answer.status, 200);
        assert_eq!(answer.body.as_text(), r#"{"sub":"1"}"#);
        let (line, headers, _) = serving.join().unwrap();
        assert_eq!(line, "GET /userinfo HTTP/1.1");
        assert!(headers.contains(&("authorization".to_owned(), "Bearer a-token".to_owned())));
    }

    #[test]
    fn a_redirect_is_answered_and_not_followed() {
        let (address, serving) = one_shot(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/elsewhere\r\nContent-Length: 0\r\n\
             Connection: close\r\n\r\n",
        );
        let answer = block_on(transport().send(HttpRequest::get(format!("{address}/x")))).unwrap();
        assert_eq!(answer.status, 302);
        assert_eq!(
            answer.header("location"),
            Some("http://127.0.0.1:9/elsewhere")
        );
        serving.join().unwrap();
    }

    #[test]
    fn a_stream_is_read_into_its_events() {
        let (address, serving) = one_shot(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 25\r\n\
             Connection: close\r\n\r\ndata: one\n\ndata: [DONE]\n\n",
        );
        let request = HttpRequest::get(format!("{address}/stream")).streaming();
        let answer = block_on(transport().send(request)).unwrap();
        assert_eq!(
            answer.body,
            Body::Events(vec!["one".to_owned(), "[DONE]".to_owned()])
        );
        serving.join().unwrap();
    }

    #[test]
    fn plain_http_is_refused_without_a_connection_by_the_shipping_client() {
        let answer = block_on(
            NetTransport::for_fire().send(HttpRequest::get("http://auth.example.invalid/x")),
        );
        assert!(
            matches!(answer, Err(TransportError::Unreachable(ref why)) if why.contains("not an https")),
            "{answer:?}"
        );
    }

    #[test]
    fn a_stream_is_split_into_its_data_payloads() {
        let stream = "event: x\ndata: {\"a\":1}\n\n: a comment\n\ndata: one\r\ndata: two\r\n\r\ndata: [DONE]\n\n";
        assert_eq!(
            events(stream),
            vec![
                "{\"a\":1}".to_owned(),
                "one\ntwo".to_owned(),
                "[DONE]".to_owned()
            ]
        );
    }
}
