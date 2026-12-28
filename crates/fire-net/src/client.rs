// SPDX-License-Identifier: Apache-2.0
//! The client itself: one address in, bytes out.
//!
//! An [`HttpClient`] holds a connection pool and the TLS configuration, so callers build one and
//! keep it. It is cheap to clone and safe to share, which is what lets a caller hand the same
//! client to several sources.

use std::fmt;
use std::time::Duration;

use crate::error::{NetError, Result, one_line};

/// How long to wait before the one retry.
///
/// Long enough that a network which is still coming up has a moment to finish, short enough that
/// a machine which is simply offline is told so rather than left waiting.
const RETRY_PAUSE: Duration = Duration::from_millis(500);

/// One fetch.
///
/// The token is deliberately not part of the address. A credential in a URL ends up in logs, in
/// redirect headers and in error messages; as a header it goes to one host and stops there.
pub struct Fetch<'a> {
    /// The address. It must be `https`.
    pub url: &'a str,
    /// The most the reply may be, in bytes. More than this is an error, not a truncation.
    pub max_bytes: u64,
    /// A bearer token, for a repository that needs one.
    pub token: Option<&'a str>,
}

impl fmt::Debug for Fetch<'_> {
    /// Shows whether a token was set and never what it is, so a `Fetch` can be put in a journal
    /// entry or an assertion without leaking the credential.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fetch")
            .field("url", &self.url)
            .field("max_bytes", &self.max_bytes)
            .field(
                "token",
                &if self.token.is_some() {
                    "[set]"
                } else {
                    "[none]"
                },
            )
            .finish()
    }
}

/// How long a fetch may take.
///
/// Two numbers rather than one: a machine behind a captive portal or a stalled proxy should fail
/// quickly on the connection, while a release archive is tens of megabytes and may legitimately
/// take a while on a slow line.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// The most the connection, including the TLS handshake, may take.
    pub connect: Duration,
    /// The most one whole fetch may take, the body included.
    pub total: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(15),
            total: Duration::from_secs(300),
        }
    }
}

/// The slowest line a whole fetch is given time for (spec F03, D-F03-46): 64 KiB a second, about
/// half a megabit.
pub const SLOWEST_LINE_BYTES_PER_S: u64 = 64 * 1024;

/// The longest a whole fetch is ever given, however large its cap.
pub const LONGEST_FETCH: Duration = Duration::from_hours(24);

/// How long one whole fetch with a cap of `max_bytes` may take (spec F03, D-F03-46): the client's
/// `total`, or the time the cap needs on the slowest line up to [`LONGEST_FETCH`], whichever is
/// longer. A small document keeps the client's total; a program an update stages gets the time
/// its size needs.
pub fn fetch_deadline(total: Duration, max_bytes: u64) -> Duration {
    let needs = Duration::from_secs(max_bytes.div_ceil(SLOWEST_LINE_BYTES_PER_S));
    total.max(needs.min(LONGEST_FETCH))
}

/// One request of any method, for a caller that reads every status itself (spec F07, D-F07-28;
/// spec F08): the sign-in exchanges and a brain's calls. Its headers may carry a credential, so
/// its `Debug` shows their names only and never the body.
pub struct Exchange<'a> {
    /// `GET`, `POST`, `PUT`, `PATCH` or `DELETE`.
    pub method: &'a str,
    /// The address. It must be `https`.
    pub url: &'a str,
    /// The headers, sent as given.
    pub headers: &'a [(String, String)],
    /// The body, for a method that carries one.
    pub body: Option<&'a [u8]>,
    /// The most the answer's body may be, in bytes. More is an error, not a truncation.
    pub max_bytes: u64,
    /// The most the whole exchange may take.
    pub deadline: Duration,
}

impl fmt::Debug for Exchange<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(name, _)| name.as_str()).collect();
        f.debug_struct("Exchange")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &names)
            .field("body_bytes", &self.body.map_or(0, <[u8]>::len))
            .field("max_bytes", &self.max_bytes)
            .field("deadline", &self.deadline)
            .finish()
    }
}

/// The answer to [`HttpClient::exchange`], whatever its status.
#[derive(Clone, PartialEq, Eq)]
pub struct Answer {
    /// The status, as the server gave it.
    pub status: u16,
    /// The headers, names lower-cased; a value that is not text is left out.
    pub headers: Vec<(String, String)>,
    /// The body, whole.
    pub body: Vec<u8>,
}

impl fmt::Debug for Answer {
    /// The body may be a token response, so only its length is shown.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Answer")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .field("body_bytes", &self.body.len())
            .finish()
    }
}

/// The answer to [`HttpClient::post_json`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posted {
    /// The status, as the server gave it.
    pub status: u16,
    /// The body, whole.
    pub body: Vec<u8>,
    /// `Retry-After`, in seconds. `None`: not stated, or not a number of seconds.
    pub retry_after_s: Option<u64>,
}

/// Fire's HTTPS client.
#[derive(Debug, Clone)]
pub struct HttpClient {
    agent: ureq::Agent,
    /// The whole-fetch time the client was made with; one fetch may get more (D-F03-46).
    total: Duration,
    /// Whether plain `http` on the loopback address is opened too: a test's server only.
    plain_loopback: bool,
}

impl HttpClient {
    /// A client that identifies itself as `user_agent`, with the default timeouts.
    ///
    /// The user agent is Fire's own name and version and nothing else: it must not carry a host
    /// name, a user name or a machine identifier (AGENTS.md rule 6).
    pub fn new(user_agent: impl Into<String>) -> Self {
        Self::with_timeouts(user_agent, Timeouts::default())
    }

    /// A client with timeouts of the caller's choosing.
    pub fn with_timeouts(user_agent: impl Into<String>, timeouts: Timeouts) -> Self {
        Self::build(user_agent.into(), timeouts, false)
    }

    /// A client that also opens a plain `http` address **on the loopback address**, for a test's
    /// server. Nothing that ships builds one.
    #[cfg(any(test, feature = "test-support"))]
    pub fn plain_loopback(user_agent: impl Into<String>) -> Self {
        Self::build(user_agent.into(), Timeouts::default(), true)
    }

    fn build(user_agent: String, timeouts: Timeouts, plain_loopback: bool) -> Self {
        let config = ureq::Agent::config_builder()
            // Plain `http` is refused by the client as well as by this crate's own check, so a
            // redirect cannot walk a fetch down to an unencrypted connection.
            .https_only(!plain_loopback)
            .user_agent(user_agent)
            .timeout_connect(Some(timeouts.connect))
            .timeout_global(Some(timeouts.total))
            // Release assets are served by a redirect to a storage host, so redirects must be
            // followed; a handful is plenty and a loop is an error rather than a hang.
            .max_redirects(5)
            .max_redirects_will_error(true)
            // No proxy is read from the environment, here as for a download (spec F05,
            // D-F05-32; spec F03, D-F03-44): the library would take one from the variables of
            // whatever started Fire, and a request would then go somewhere nobody chose. A
            // proxy, when Fire supports one, is a setting a person makes.
            .proxy(None)
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
            total: timeouts.total,
            plain_loopback,
        }
    }

    /// Whether this client opens `url` at all.
    fn opens(&self, url: &str) -> bool {
        is_https(url) || (self.plain_loopback && crate::download::is_plain_loopback(url))
    }

    /// A one-line description for the journal and for `fire kb status`.
    ///
    /// It names the shape of the stack and not the crates it is made of, because this string is
    /// shown to a user who is trying to work out why a sync failed.
    pub fn describe(&self) -> String {
        "the HTTPS client built into Fire, with its root certificates compiled in".to_owned()
    }

    /// Fetches one address, or says why it could not.
    ///
    /// A failure to reach the other end is tried once more after a short pause, because a
    /// machine that has just woken or just joined a network fails the first attempt and succeeds
    /// on the second. Nothing else is retried ([`NetError::is_worth_retrying`]). A fetch is a
    /// `GET` and changes nothing at the far end, so repeating one is safe.
    pub fn get(&self, fetch: &Fetch<'_>) -> Result<Vec<u8>> {
        match self.fetch_once(fetch) {
            Err(error) if error.is_worth_retrying() => {
                std::thread::sleep(RETRY_PAUSE);
                self.fetch_once(fetch)
            }
            other => other,
        }
    }

    /// Posts a JSON body to one address and reads the answer, whatever its status (spec F18,
    /// `AR-F03-42`): the stats ingest answers a refusal as a document the caller reads. The
    /// answer's body is capped at `max_bytes`; more is an error, not a truncation.
    ///
    /// It is never retried: a `POST` changes something at the far end, and the caller keeps its
    /// own back-off. Nothing is sent but the body, its type and this client's user agent.
    pub fn post_json(&self, url: &str, body: &[u8], max_bytes: u64) -> Result<Posted> {
        if !is_https(url) {
            return Err(NetError::NotHttps(url.to_owned()));
        }
        let mut response = self
            .agent
            .post(url)
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(fetch_deadline(self.total, max_bytes)))
            .build()
            .header("content-type", "application/json")
            .send(body)
            .map_err(|error| map(url, error))?;
        let status = response.status().as_u16();
        let retry_after_s = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse().ok());
        let body = response
            .body_mut()
            .with_config()
            .limit(max_bytes)
            .read_to_vec()
            .map_err(|error| map(url, error))?;
        Ok(Posted {
            status,
            body,
            retry_after_s,
        })
    }

    /// Sends one request of any method and reads the answer, whatever its status (spec F07,
    /// D-F07-28): the caller reads a refusal as a document, the way a sign-in reads
    /// `authorization_pending`.
    ///
    /// It is never retried and never follows a redirect: the answer is the one the address gave.
    /// The answer's body is capped at `max_bytes`, against the declared length first and then
    /// while reading.
    pub fn exchange(&self, exchange: &Exchange<'_>) -> Result<Answer> {
        let url = exchange.url;
        if !self.opens(url) {
            return Err(NetError::NotHttps(url.to_owned()));
        }
        let method = exchange.method.to_ascii_uppercase();
        let sent = match method.as_str() {
            "GET" | "DELETE" => {
                let builder = if method == "GET" {
                    self.agent.get(url)
                } else {
                    self.agent.delete(url)
                };
                let mut request = builder
                    .config()
                    .http_status_as_error(false)
                    .max_redirects(0)
                    .max_redirects_will_error(false)
                    .timeout_global(Some(exchange.deadline))
                    .build();
                for (name, value) in exchange.headers {
                    request = request.header(name.as_str(), value.as_str());
                }
                request.call()
            }
            "POST" | "PUT" | "PATCH" => {
                let builder = match method.as_str() {
                    "POST" => self.agent.post(url),
                    "PUT" => self.agent.put(url),
                    _ => self.agent.patch(url),
                };
                let mut request = builder
                    .config()
                    .http_status_as_error(false)
                    .max_redirects(0)
                    .max_redirects_will_error(false)
                    .timeout_global(Some(exchange.deadline))
                    .build();
                for (name, value) in exchange.headers {
                    request = request.header(name.as_str(), value.as_str());
                }
                request.send(exchange.body.unwrap_or_default())
            }
            other => {
                return Err(NetError::Unreachable {
                    url: url.to_owned(),
                    detail: format!("`{other}` is not a method this client sends"),
                });
            }
        };
        let mut response = sent.map_err(|error| map(url, error))?;
        if let Some(declared) = content_length(&response)
            && declared > exchange.max_bytes
        {
            return Err(NetError::TooLarge {
                url: url.to_owned(),
                max_bytes: exchange.max_bytes,
            });
        }
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| (name.as_str().to_lowercase(), value.to_owned()))
            })
            .collect();
        let body = response
            .body_mut()
            .with_config()
            .limit(exchange.max_bytes)
            .read_to_vec()
            .map_err(|error| map(url, error))?;
        Ok(Answer {
            status,
            headers,
            body,
        })
    }

    /// One attempt.
    ///
    /// The cap is enforced twice: once against the length the server declares, so an oversized
    /// file is refused before it is pulled down, and once while reading, because a server is
    /// free to declare nothing or to lie.
    fn fetch_once(&self, fetch: &Fetch<'_>) -> Result<Vec<u8>> {
        let url = fetch.url;
        if !is_https(url) {
            return Err(NetError::NotHttps(url.to_owned()));
        }

        // The client's total, or the time this fetch's cap needs on a slow line (D-F03-46).
        let mut request = self
            .agent
            .get(url)
            .config()
            .timeout_global(Some(fetch_deadline(self.total, fetch.max_bytes)))
            .build();
        if let Some(token) = fetch.token {
            request = request.header("authorization", format!("Bearer {token}"));
        }

        let mut response = request.call().map_err(|error| map(url, error))?;

        if let Some(declared) = content_length(&response)
            && declared > fetch.max_bytes
        {
            return Err(NetError::TooLarge {
                url: url.to_owned(),
                max_bytes: fetch.max_bytes,
            });
        }

        response
            .body_mut()
            .with_config()
            .limit(fetch.max_bytes)
            .read_to_vec()
            .map_err(|error| map(url, error))
    }
}

/// Turns a client error into one of ours, keeping the distinctions a caller acts on.
pub(crate) fn map(url: &str, error: ureq::Error) -> NetError {
    match error {
        ureq::Error::StatusCode(status) => NetError::Status {
            url: url.to_owned(),
            status,
        },
        ureq::Error::BodyExceedsLimit(max_bytes) => NetError::TooLarge {
            url: url.to_owned(),
            max_bytes,
        },
        ureq::Error::Timeout(_) => NetError::Timeout {
            url: url.to_owned(),
        },
        ureq::Error::RequireHttpsOnly(_) => NetError::NotHttps(url.to_owned()),
        // A certificate that does not check out, or a handshake that fails, is kept apart from
        // "could not be reached": one of them may be someone interposing, and it is not retried.
        tls @ (ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::Pem(_)) => {
            NetError::Tls {
                url: url.to_owned(),
                detail: one_line(&tls),
            }
        }
        other => NetError::Unreachable {
            url: url.to_owned(),
            detail: one_line(&other),
        },
    }
}

/// Whether an address is one this client will open.
///
/// The scheme is compared without case because a URL scheme is case-insensitive, and the check
/// is a prefix test rather than a parse: this is a gate, and the client parses the address
/// properly a moment later.
pub(crate) fn is_https(url: &str) -> bool {
    url.len() > "https://".len() && url[.."https://".len()].eq_ignore_ascii_case("https://")
}

/// The length the server declared, when it declared one that makes sense.
fn content_length(response: &ureq::http::Response<ureq::Body>) -> Option<u64> {
    response
        .headers()
        .get(ureq::http::header::CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> HttpClient {
        HttpClient::new("fire-test/0")
    }

    #[test]
    fn a_plain_http_address_is_refused_without_opening_a_connection() {
        // The address is one nothing listens on: if the client tried to open it the test would
        // fail slowly instead of refusing immediately.
        let error = client()
            .get(&Fetch {
                url: "http://127.0.0.1:1/latest.json",
                max_bytes: 1024,
                token: None,
            })
            .unwrap_err();
        assert_eq!(error.kind(), "not-https");
        assert_eq!(error.url(), "http://127.0.0.1:1/latest.json");
    }

    #[test]
    fn a_post_to_a_plain_http_address_is_refused_without_opening_a_connection() {
        let error = client()
            .post_json("http://127.0.0.1:1/v1/rows", b"{}", 1024)
            .unwrap_err();
        assert_eq!(error.kind(), "not-https");
    }

    #[test]
    fn an_address_that_is_not_an_address_is_refused_the_same_way() {
        for bad in [
            "ftp://example.org/x",
            "example.org/x",
            "https://",
            "",
            "/releases/download/x",
        ] {
            let error = client()
                .get(&Fetch {
                    url: bad,
                    max_bytes: 16,
                    token: None,
                })
                .unwrap_err();
            assert_eq!(error.kind(), "not-https", "{bad}");
        }
    }

    #[test]
    fn the_scheme_is_read_without_case() {
        assert!(is_https("https://example.org/x"));
        assert!(is_https("HTTPS://example.org/x"));
        assert!(!is_https("http://example.org/x"));
        assert!(!is_https("https://"));
    }

    #[test]
    fn a_fetch_never_shows_its_token() {
        let debug = format!(
            "{:?}",
            Fetch {
                url: "https://example.org/x",
                max_bytes: 1,
                token: Some("a-real-looking-token"),
            }
        );
        assert!(debug.contains("[set]"));
        assert!(!debug.contains("a-real-looking-token"));
    }

    #[test]
    fn only_a_failure_to_reach_the_other_end_is_tried_again() {
        assert!(
            NetError::Unreachable {
                url: "https://example.org/x".to_owned(),
                detail: "the name does not resolve".to_owned(),
            }
            .is_worth_retrying()
        );
        assert!(
            NetError::Timeout {
                url: "https://example.org/x".to_owned(),
            }
            .is_worth_retrying()
        );
        // A server that answered has made up its mind, and the other two are our own decisions.
        assert!(
            !NetError::Status {
                url: "https://example.org/x".to_owned(),
                status: 404,
            }
            .is_worth_retrying()
        );
        assert!(
            !NetError::TooLarge {
                url: "https://example.org/x".to_owned(),
                max_bytes: 16,
            }
            .is_worth_retrying()
        );
        assert!(!NetError::NotHttps("http://example.org/x".to_owned()).is_worth_retrying());
        // A connection that could not be secured must read as that, not as a flaky line.
        assert!(
            !NetError::Tls {
                url: "https://example.org/x".to_owned(),
                detail: "the certificate is not trusted".to_owned(),
            }
            .is_worth_retrying()
        );
    }

    #[test]
    fn the_timeouts_are_the_documented_ones() {
        let timeouts = Timeouts::default();
        assert_eq!(timeouts.connect, Duration::from_secs(15));
        assert_eq!(timeouts.total, Duration::from_secs(300));
    }

    /// No large download depends on the 300 s default (spec F03, D-F03-46, A-F03-31; F20 HR-9):
    /// every cap gets at least the time it needs on the slowest line, up to a day, and never less
    /// than the client's own total; a document keeps exactly the client's total.
    #[test]
    fn a_whole_fetch_gets_the_time_its_cap_needs() {
        const MIB: u64 = 1024 * 1024;
        let total = Timeouts::default().total;
        // Up to what 300 s carries at 64 KiB a second (18.75 MiB), the total is the deadline.
        for cap in [
            0,
            1,
            64 * 1024,
            MIB,
            18 * MIB,
            300 * SLOWEST_LINE_BYTES_PER_S,
        ] {
            assert_eq!(fetch_deadline(total, cap), total, "{cap}");
        }
        // Above it, the cap's own time: a 60 MB program, a 256 MiB knowledge-base archive.
        assert_eq!(
            fetch_deadline(total, 300 * SLOWEST_LINE_BYTES_PER_S + 1),
            Duration::from_secs(301)
        );
        assert_eq!(fetch_deadline(total, 60_000_000), Duration::from_secs(916));
        assert_eq!(fetch_deadline(total, 256 * MIB), Duration::from_secs(4096));
        // Never more than a day, however large the cap.
        assert_eq!(fetch_deadline(total, u64::MAX), LONGEST_FETCH);
        // The property, over caps of every size: never less than the cap needs (up to a day),
        // never less than the client's total.
        let mut cap = 1_u64;
        while cap < u64::MAX / 3 {
            let deadline = fetch_deadline(total, cap);
            let needs = Duration::from_secs(cap / SLOWEST_LINE_BYTES_PER_S).min(LONGEST_FETCH);
            assert!(deadline >= needs && deadline >= total, "{cap}");
            cap = cap * 3 + 1;
        }
        // A caller's own shorter total stays its own for a small fetch.
        let short = Duration::from_secs(20);
        assert_eq!(fetch_deadline(short, 1024), short);
    }
}
