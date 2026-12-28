// SPDX-License-Identifier: Apache-2.0
//! The browser flow, with a listener on this machine (spec F08, D-F08-3).
//!
//! The one place in this workspace that opens a socket in a test, because it is the one place
//! where the socket *is* the behaviour: the provider sends the person back to a port on their own
//! machine, and Fire has to be listening on it.
//!
//! It waits for the one request that carries the answer, checks the `state` it gets back byte for
//! byte against the one it sent, answers with a page that says sign-in is complete, and closes. A
//! callback with the wrong `state` is dropped without a token exchange and without anything from
//! the request being echoed back into the page. Whatever else reaches the port does not end the
//! wait (D-F08-22).

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::error::AuthError;
use crate::issuer::Metadata;
use crate::pkce::{Verifier, urldecode, urlencode};
use crate::provider::Client;

/// How long the listener waits for the person to come back.
pub const DEADLINE: Duration = Duration::from_secs(300);

/// How long to wait between two attempts to accept.
const POLL: Duration = Duration::from_millis(50);

/// How long one connection may take to send its request.
const REQUEST_DEADLINE: Duration = Duration::from_secs(5);

/// The most that is read of one request. A browser may send every cookie it keeps for this
/// machine's address, whichever port it got them from.
const MOST_REQUEST_BYTES: usize = 64 * 1024;

/// The page the browser lands on. It says one thing and holds nothing from the request.
const DONE_PAGE: &str = "<!doctype html><meta charset=\"utf-8\"><title>Signed in</title>\
<body style=\"font:16px system-ui;margin:4rem\"><h1>Signed in</h1>\
<p>You can close this tab and go back to Fire.</p>";

/// The page for a request that is not the answer. It holds nothing from the request either.
const OTHER_PAGE: &str = "<!doctype html><meta charset=\"utf-8\"><title>Not this sign-in</title>\
<body style=\"font:16px system-ui;margin:4rem\"><h1>Not this sign-in</h1>\
<p>Fire is waiting for another page. Sign in on the one it opened last.</p>";

/// A listener waiting for the browser to come back.
pub struct Loopback {
    listener: TcpListener,
    verifier: Verifier,
    state: String,
    port: u16,
}

impl Loopback {
    /// Binds a port the system picks, on this machine only.
    pub fn bind() -> Result<Self, AuthError> {
        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|error| AuthError::NoBrowser {
                reason: format!("no loopback port could be bound ({error})"),
            })?;
        let port = listener
            .local_addr()
            .map_err(|error| AuthError::NoBrowser {
                reason: error.to_string(),
            })?
            .port();
        Ok(Self {
            listener,
            verifier: Verifier::generate()?,
            state: crate::pkce::random_token(16)?,
            port,
        })
    }

    /// The port it is listening on.
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// Where the provider sends the person back to.
    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}/callback", self.port)
    }

    /// The value that ties the answer to this request.
    pub fn state(&self) -> &str {
        &self.state
    }

    /// The proof key of this flow.
    pub const fn verifier(&self) -> &Verifier {
        &self.verifier
    }

    /// The address to open in the browser, asking as `client`.
    pub fn authorize_url(&self, metadata: &Metadata, client: &Client) -> Result<String, AuthError> {
        let endpoint =
            metadata
                .authorization_endpoint
                .as_deref()
                .ok_or_else(|| AuthError::Malformed {
                    what: "the sign-in service publishes no authorization endpoint".to_owned(),
                })?;
        let query = [
            ("response_type", "code"),
            ("client_id", client.id()),
            ("redirect_uri", &self.redirect_uri()),
            ("scope", client.scope()),
            ("state", &self.state),
            ("code_challenge", &self.verifier.challenge()),
            ("code_challenge_method", "S256"),
        ]
        .iter()
        .map(|(name, value)| format!("{}={}", urlencode(name), urlencode(value)))
        .collect::<Vec<_>>()
        .join("&");
        Ok(format!("{endpoint}?{query}"))
    }

    /// Waits for the browser, and gives back the code and the proof key that go with it.
    ///
    /// Takes the listener with it, so the port is closed the moment the answer is served.
    pub fn wait_for_code(self, deadline: Duration) -> Result<(String, Verifier), AuthError> {
        self.wait(deadline, REQUEST_DEADLINE)
    }

    fn wait(
        self,
        deadline: Duration,
        per_request: Duration,
    ) -> Result<(String, Verifier), AuthError> {
        self.listener
            .set_nonblocking(true)
            .map_err(|error| AuthError::NoBrowser {
                reason: error.to_string(),
            })?;
        let until = Instant::now() + deadline;
        let mut without_an_answer = AuthError::TimedOut;
        while Instant::now() < until {
            match self.listener.accept() {
                Ok((stream, _)) => match self.serve(stream, per_request) {
                    Some(Ok(code)) => return Ok((code, self.verifier)),
                    Some(Err(AuthError::StateMismatch)) => {
                        without_an_answer = AuthError::StateMismatch;
                    }
                    Some(Err(error)) => return Err(error),
                    None => {}
                },
                Err(error) if error.kind() == ErrorKind::WouldBlock => std::thread::sleep(POLL),
                // A connection that was gone before it was taken.
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::ConnectionAborted
                            | ErrorKind::ConnectionReset
                            | ErrorKind::Interrupted
                    ) => {}
                Err(error) => {
                    return Err(AuthError::NoBrowser {
                        reason: error.to_string(),
                    });
                }
            }
        }
        Err(without_an_answer)
    }

    /// Reads one request and answers it: what the callback carried, or `None` for a request that
    /// is no callback.
    fn serve(&self, mut stream: TcpStream, within: Duration) -> Option<Result<String, AuthError>> {
        let line = request_line(&mut stream, within)?;
        let result = is_callback(&line).then(|| read_callback(&line, &self.state));
        let (status, page) = match &result {
            None => ("404 Not Found", OTHER_PAGE),
            Some(Err(AuthError::StateMismatch)) => ("400 Bad Request", OTHER_PAGE),
            // The page is the same whatever the answer was.
            Some(_) => ("200 OK", DONE_PAGE),
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        let _ = stream.flush();
        result
    }
}

/// The first line of the request `stream` sends, or `None` when no whole line came `within` the
/// time one request has.
fn request_line(stream: &mut TcpStream, within: Duration) -> Option<String> {
    // Windows hands on the listener's way of not waiting to what it accepts.
    stream.set_nonblocking(false).ok()?;
    stream.set_write_timeout(Some(within)).ok()?;
    let until = Instant::now() + within;
    let mut request = Vec::new();
    let mut chunk = [0_u8; 4096];
    // To the end of the headers, so that the browser is done sending when it is answered.
    while !request.ends_with(b"\r\n\r\n") && request.len() < MOST_REQUEST_BYTES {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        stream.set_read_timeout(Some(left)).ok()?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => request.extend_from_slice(&chunk[..read]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let end = request.iter().position(|byte| *byte == b'\n')?;
    Some(String::from_utf8_lossy(&request[..end]).into_owned())
}

/// Whether a request line asks for the address the provider sends the person back to.
fn is_callback(request_line: &str) -> bool {
    let target = request_line.split_whitespace().nth(1).unwrap_or_default();
    let path = target.split_once('?').map_or(target, |(path, _)| path);
    path == "/callback"
}

/// Reads the request line of the callback: the code, or the reason there is none.
fn read_callback(request_line: &str, expected_state: &str) -> Result<String, AuthError> {
    let target = request_line
        .split_whitespace()
        .nth(1)
        .ok_or(AuthError::StateMismatch)?;
    let query = target.split_once('?').map_or("", |(_, query)| query);
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for pair in query.split('&') {
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        match name {
            "code" => code = Some(urldecode(value)),
            "state" => state = Some(urldecode(value)),
            "error" => error = Some(urldecode(value)),
            _ => {}
        }
    }
    // The state is checked first: an answer that does not belong to this request is not read.
    if state.as_deref() != Some(expected_state) {
        return Err(AuthError::StateMismatch);
    }
    if let Some(code) = error {
        return Err(match code.as_str() {
            "access_denied" => AuthError::Denied,
            other => AuthError::Refused {
                reason: other.to_owned(),
            },
        });
    }
    code.ok_or_else(|| AuthError::Malformed {
        what: "the callback carried no code".to_owned(),
    })
}

/// Opens an address in the person's browser, without a shell.
pub fn open_browser(url: &str) -> Result<(), AuthError> {
    let mut command = if cfg!(target_os = "windows") {
        let mut command = Command::new("rundll32");
        command.args(["url.dll,FileProtocolHandler", url]);
        command
    } else if cfg!(target_os = "macos") {
        let mut command = Command::new("open");
        command.arg(url);
        command
    } else {
        let mut command = Command::new("xdg-open");
        command.arg(url);
        command
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| AuthError::NoBrowser {
            reason: format!("a browser could not be opened ({error})"),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{AuthConfig, Provider};

    fn rauthy() -> Client {
        AuthConfig::of(Provider::Rauthy).unwrap().client().unwrap()
    }

    fn metadata() -> Metadata {
        Metadata {
            authorization_endpoint: Some("https://auth.example.invalid/authorize".to_owned()),
            device_authorization_endpoint: None,
            token_endpoint: "https://auth.example.invalid/token".to_owned(),
            revocation_endpoint: None,
            userinfo_endpoint: None,
        }
    }

    fn knock(port: u16, query: &str) {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        write!(
            stream,
            "GET /callback?{query} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
        )
        .unwrap();
        stream.flush().unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
    }

    #[test]
    fn the_address_carries_the_challenge_and_not_the_verifier() {
        let loopback = Loopback::bind().unwrap();
        let url = loopback.authorize_url(&metadata(), &rauthy()).unwrap();
        assert!(url.starts_with("https://auth.example.invalid/authorize?"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains(&urlencode(&loopback.verifier().challenge())));
        assert!(
            !url.contains(loopback.verifier().as_str()),
            "the verifier stays on this machine until the exchange"
        );
        assert!(url.contains(&urlencode(&loopback.redirect_uri())));
        assert!(url.contains("scope=fire%3Asetup&"));
        assert!(url.contains("client_id=ever-fire&"));
        assert!(!url.contains("client_secret"));
    }

    #[test]
    fn with_ever_id_the_address_names_its_client_and_asks_for_openid_too() {
        let ever_id = AuthConfig::of(Provider::EverId)
            .unwrap()
            .with_client_id("312345678901234567")
            .unwrap()
            .client()
            .unwrap();
        let loopback = Loopback::bind().unwrap();
        let url = loopback.authorize_url(&metadata(), &ever_id).unwrap();
        assert!(url.contains("client_id=312345678901234567&"), "{url}");
        assert!(
            url.contains("scope=openid%20email%20offline_access&"),
            "{url}"
        );
        assert!(url.contains("response_type=code&"), "{url}");
        assert!(url.contains("code_challenge_method=S256"), "{url}");
        assert!(
            url.contains(&format!("state={}&", urlencode(loopback.state()))),
            "{url}"
        );
        assert!(!url.contains("client_secret"));
    }

    #[test]
    fn one_request_is_served_and_then_the_port_is_closed() {
        let loopback = Loopback::bind().unwrap();
        let port = loopback.port();
        let state = loopback.state().to_owned();
        let knocker =
            std::thread::spawn(move || knock(port, &format!("code=a-code&state={state}")));

        let (code, _verifier) = loopback.wait_for_code(Duration::from_secs(5)).unwrap();
        assert_eq!(code, "a-code");
        knocker.join().unwrap();

        let closed = TcpStream::connect_timeout(
            &(Ipv4Addr::LOCALHOST, port).into(),
            Duration::from_millis(200),
        );
        assert!(closed.is_err(), "the listener is gone with the flow");
    }

    #[test]
    fn a_callback_that_does_not_belong_to_this_request_is_refused() {
        let loopback = Loopback::bind().unwrap();
        let port = loopback.port();
        let knocker =
            std::thread::spawn(move || knock(port, "code=a-code&state=not-the-one-fire-sent"));
        let error = loopback.wait_for_code(Duration::from_secs(5)).unwrap_err();
        assert_eq!(error, AuthError::StateMismatch);
        knocker.join().unwrap();
    }

    /// What is sent to the port, piece after piece, and what comes back.
    fn send(port: u16, pieces: &[&str], between: Duration) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        for piece in pieces {
            std::thread::sleep(between);
            if stream.write_all(piece.as_bytes()).is_err() {
                break;
            }
        }
        let _ = stream.shutdown(std::net::Shutdown::Write);
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
    }

    #[test]
    fn a_request_that_comes_a_moment_after_its_connection_is_read() {
        let loopback = Loopback::bind().unwrap();
        let port = loopback.port();
        let first = "GET /callback?code=a-code&st";
        let rest = format!("ate={} HTTP/1.1\r\nHost: x\r\n\r\n", loopback.state());
        let knocker =
            std::thread::spawn(move || send(port, &[first, &rest], Duration::from_millis(300)));
        let (code, _) = loopback.wait_for_code(Duration::from_secs(10)).unwrap();
        assert_eq!(code, "a-code");
        assert!(knocker.join().unwrap().contains("Signed in"));
    }

    #[test]
    fn what_is_not_the_answer_does_not_end_the_wait() {
        let loopback = Loopback::bind().unwrap();
        let port = loopback.port();
        let state = loopback.state().to_owned();
        let knocker = std::thread::spawn(move || {
            let now = Duration::ZERO;
            // Connected and gone, with nothing or with something that is no request.
            drop(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap());
            send(port, &["\u{16}\u{3}\u{1}"], now);
            send(port, &[&"a".repeat(2 * MOST_REQUEST_BYTES)], now);
            // Never done sending.
            send(port, &["a"; 40], Duration::from_millis(20));
            let icon = send(port, &["GET /favicon.ico HTTP/1.1\r\n\r\n"], now);
            let other = "GET /callback?code=other&state=other HTTP/1.1\r\n\r\n";
            let other = send(port, &[other], now);
            let ours = format!("GET /callback?code=a-code&state={state} HTTP/1.1\r\n\r\n");
            (icon, other, send(port, &[&ours], now))
        });
        let (code, _) = loopback
            .wait(Duration::from_secs(30), Duration::from_millis(400))
            .unwrap();
        assert_eq!(code, "a-code");
        let (icon, other, ours) = knocker.join().unwrap();
        assert!(icon.starts_with("HTTP/1.1 404 "), "{icon}");
        assert!(other.starts_with("HTTP/1.1 400 "), "{other}");
        assert!(ours.starts_with("HTTP/1.1 200 "), "{ours}");
    }

    #[test]
    fn nothing_happening_times_out() {
        let loopback = Loopback::bind().unwrap();
        let error = loopback
            .wait_for_code(Duration::from_millis(150))
            .unwrap_err();
        assert_eq!(error, AuthError::TimedOut);
    }

    #[test]
    fn the_request_line_is_read_without_a_socket() {
        let good = "GET /callback?code=a-code&state=s1 HTTP/1.1";
        assert_eq!(read_callback(good, "s1").unwrap(), "a-code");

        assert_eq!(
            read_callback(good, "another").unwrap_err(),
            AuthError::StateMismatch
        );
        assert_eq!(
            read_callback("GET /callback?error=access_denied&state=s1 HTTP/1.1", "s1").unwrap_err(),
            AuthError::Denied
        );
        assert_eq!(
            read_callback("GET /callback?error=server_error&state=s1 HTTP/1.1", "s1").unwrap_err(),
            AuthError::Refused {
                reason: "server_error".to_owned()
            }
        );
        assert!(matches!(
            read_callback("GET /callback?state=s1 HTTP/1.1", "s1"),
            Err(AuthError::Malformed { .. })
        ));
        // An answer with no state at all is not read, whatever else it carries.
        assert_eq!(
            read_callback("GET /callback?code=a-code HTTP/1.1", "s1").unwrap_err(),
            AuthError::StateMismatch
        );
    }

    #[test]
    fn a_percent_encoded_code_is_decoded() {
        assert_eq!(
            read_callback("GET /callback?code=a%2Fcode&state=s1 HTTP/1.1", "s1").unwrap(),
            "a/code"
        );
    }

    #[test]
    fn the_page_holds_nothing_from_the_request() {
        for page in [DONE_PAGE, OTHER_PAGE] {
            assert!(!page.contains("code"));
            assert!(!page.contains("state"));
            assert!(!page.contains("{}"));
        }
    }

    #[test]
    fn every_flow_gets_its_own_state_and_verifier() {
        let first = Loopback::bind().unwrap();
        let second = Loopback::bind().unwrap();
        assert_ne!(first.state(), second.state());
        assert_ne!(first.verifier().as_str(), second.verifier().as_str());
        assert_ne!(first.port(), second.port());
    }
}
