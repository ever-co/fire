// SPDX-License-Identifier: Apache-2.0
//! Who a request is addressed to, and which page made it (spec F12, D-F12-6, D-F12-7, D-F12-12).
//!
//! A browser will send a request to a port on this machine for any page that asks. Two headers
//! say enough to refuse those requests, and the browser — not the page — writes both:
//!
//! - **`Host`** is the name the page's request was addressed to. A page that reached this server
//!   by having its own host name re-pointed at `127.0.0.1` still sends its own name here.
//! - **`Origin`** (and `Sec-Fetch-Site`, on requests that carry no `Origin`) is the page the
//!   request came from.
//!
//! Both are checked before the token, so that neither attack is helped by a token the attacker
//! has somehow obtained.

use crate::auth;
use crate::error::{ApiError, Reason};
use crate::http::request::Request;

/// Query parameter names that mean "here is a credential", in lower case.
const CREDENTIAL_PARAMETERS: [&str; 10] = [
    "token",
    "access_token",
    "admin_token",
    "launch_token",
    "session_token",
    "auth",
    "authorization",
    "key",
    "api_key",
    "bearer",
];

/// The names this server answers to, for the port it is actually bound to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Authority {
    /// `127.0.0.1:<port>`.
    address: String,
    /// `localhost:<port>`, compared without regard to letter case.
    name: String,
}

impl Authority {
    /// The authority of a server bound to `port` on the loopback address.
    pub(crate) fn new(port: u16) -> Self {
        Self {
            address: format!("127.0.0.1:{port}"),
            name: format!("localhost:{port}"),
        }
    }

    /// The port this server is bound to.
    pub(crate) fn port(&self) -> u16 {
        self.address
            .rsplit_once(':')
            .and_then(|(_, port)| port.parse().ok())
            .unwrap_or_default()
    }

    /// Whether `value` names this server, as a `Host` header would.
    fn is_this_server(&self, value: &str) -> bool {
        value == self.address || value.eq_ignore_ascii_case(&self.name)
    }

    /// The `Host` check: exactly one header, naming the bound address and port.
    pub(crate) fn check_host(&self, request: &Request) -> Result<(), ApiError> {
        match request.host.as_slice() {
            [host] if self.is_this_server(host) => Ok(()),
            _ => Err(ApiError::refused(Reason::HostNotAllowed)),
        }
    }

    /// The `Origin` and fetch-metadata check.
    ///
    /// A request with neither header was not made by a page of another site — a browser adds
    /// at least one of them to every such request — and goes on to the token.
    pub(crate) fn check_origin(&self, request: &Request) -> Result<(), ApiError> {
        let refused = || Err(ApiError::refused(Reason::OriginNotAllowed));
        match request.origin.as_slice() {
            [] => {}
            [origin] => {
                // The scheme is spelled as browsers serialise it, in lower case; the rest is an
                // authority and follows the `Host` rule.
                let Some(authority) = origin.strip_prefix("http://") else {
                    return refused();
                };
                if !self.is_this_server(authority) {
                    return refused();
                }
            }
            _ => return refused(),
        }
        match request.fetch_site.as_slice() {
            [] => Ok(()),
            // `none` is a request the user made themselves, by typing an address.
            [site] if site == "same-origin" || site == "none" => Ok(()),
            _ => refused(),
        }
    }
}

/// Refuses a request whose address carries something shaped like a credential.
///
/// It runs before the token is looked at and does not look at it: a secret that has been put in
/// a URL has been exposed whether or not it is right, and the caller has to be told.
///
/// A WebSocket opening's offer of sub-protocols is the other half of the address a page's
/// `new WebSocket(url, protocols)` is given, and what is offered there is handed to the engine
/// (spec F11, D-F11-116): a Fire token in it is refused the same way, before anything is opened.
pub(crate) fn check_no_credential_in_address(request: &Request) -> Result<(), ApiError> {
    let refused = Err(ApiError::refused(Reason::CredentialInUrl));
    if auth::holds_token_prefix(&request.path) {
        return refused;
    }
    if request
        .websocket
        .protocols
        .as_deref()
        .is_some_and(auth::holds_token_prefix)
    {
        return refused;
    }
    let Some(query) = &request.query else {
        return Ok(());
    };
    if auth::holds_token_prefix(query) {
        return refused;
    }
    let named_like_a_credential = query.split(['&', ';']).any(|pair| {
        let name = pair.split('=').next().unwrap_or_default();
        CREDENTIAL_PARAMETERS
            .iter()
            .any(|known| name.eq_ignore_ascii_case(known))
    });
    if named_like_a_credential {
        return refused;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::request::Verb;

    fn request() -> Request {
        Request {
            verb: Verb::Get,
            path: "/fire/v1/status".to_owned(),
            query: None,
            host: vec!["127.0.0.1:3473".to_owned()],
            origin: Vec::new(),
            fetch_site: Vec::new(),
            authorization: Vec::new(),
            content_length: None,
            content_type: None,
            challenges: Vec::new(),
            media_types: Vec::new(),
            idempotency_keys: Vec::new(),
            accept: None,
            websocket: crate::http::request::WebSocketOpening::default(),
            body_start: Vec::new(),
        }
    }

    fn with_host(values: &[&str]) -> Request {
        Request {
            host: values.iter().map(|value| (*value).to_owned()).collect(),
            ..request()
        }
    }

    fn with_origin(values: &[&str]) -> Request {
        Request {
            origin: values.iter().map(|value| (*value).to_owned()).collect(),
            ..request()
        }
    }

    fn with_target(path: &str, query: Option<&str>) -> Request {
        Request {
            path: path.to_owned(),
            query: query.map(str::to_owned),
            ..request()
        }
    }

    #[test]
    fn the_bound_address_and_port_are_the_only_hosts() {
        let authority = Authority::new(3473);
        for good in [
            "127.0.0.1:3473",
            "localhost:3473",
            "LOCALHOST:3473",
            "LocalHost:3473",
        ] {
            assert!(authority.check_host(&with_host(&[good])).is_ok(), "{good}");
        }
        for bad in [
            "attacker.example",
            "attacker.example:3473",
            "127.0.0.1",
            "localhost",
            "127.0.0.1:3474",
            "localhost:80",
            "localhost.:3473",
            "127.0.0.1:3473.attacker.example",
            "127.0.0.1:3473@attacker.example",
            "127.1:3473",
            "[::1]:3473",
            "0.0.0.0:3473",
            "",
        ] {
            let refusal = authority.check_host(&with_host(&[bad])).unwrap_err();
            assert_eq!(refusal.reason(), Some("HOST_NOT_ALLOWED"), "{bad}");
        }
    }

    #[test]
    fn no_host_and_two_hosts_are_both_refused() {
        let authority = Authority::new(3473);
        assert!(authority.check_host(&with_host(&[])).is_err());
        assert!(
            authority
                .check_host(&with_host(&["127.0.0.1:3473", "127.0.0.1:3473"]))
                .is_err()
        );
        assert!(
            authority
                .check_host(&with_host(&["127.0.0.1:3473", "attacker.example"]))
                .is_err()
        );
    }

    #[test]
    fn only_the_servers_own_origin_is_an_origin() {
        let authority = Authority::new(3473);
        assert!(authority.check_origin(&request()).is_ok());
        for good in ["http://127.0.0.1:3473", "http://localhost:3473"] {
            assert!(
                authority.check_origin(&with_origin(&[good])).is_ok(),
                "{good}"
            );
        }
        for bad in [
            "http://attacker.example",
            "null",
            "http://127.0.0.1:5173",
            "http://localhost",
            "https://127.0.0.1:3473",
            "HTTP://127.0.0.1:3473",
            "http://127.0.0.1:3473/",
            "http://127.0.0.1:3473.attacker.example",
            "",
        ] {
            let refusal = authority.check_origin(&with_origin(&[bad])).unwrap_err();
            assert_eq!(refusal.reason(), Some("ORIGIN_NOT_ALLOWED"), "{bad}");
        }
        assert!(
            authority
                .check_origin(&with_origin(&[
                    "http://127.0.0.1:3473",
                    "http://127.0.0.1:3473"
                ]))
                .is_err()
        );
    }

    #[test]
    fn a_request_the_browser_says_came_from_another_site_is_refused() {
        let authority = Authority::new(3473);
        let fetch_site = |value: &str| Request {
            fetch_site: vec![value.to_owned()],
            ..request()
        };
        assert!(authority.check_origin(&fetch_site("same-origin")).is_ok());
        assert!(authority.check_origin(&fetch_site("none")).is_ok());
        for bad in ["cross-site", "same-site", "Same-Origin", ""] {
            assert!(authority.check_origin(&fetch_site(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_credential_in_the_address_is_refused_wherever_it_sits() {
        for (path, query) in [
            ("/fire/v1/status", Some("token=abc")),
            ("/fire/v1/status", Some("a=1&ACCESS_TOKEN=abc")),
            ("/fire/v1/status", Some("a=1;key=abc")),
            ("/fire/v1/status", Some("authorization")),
            ("/fire/v1/status", Some("x=fire_adm_00")),
            ("/fire/v1/status", Some("x=fire_ses_00")),
            ("/fire/v1/status/fire_lch_00", None),
        ] {
            let refusal = check_no_credential_in_address(&with_target(path, query)).unwrap_err();
            assert_eq!(
                refusal.reason(),
                Some("CREDENTIAL_IN_URL"),
                "{path} {query:?}"
            );
        }
        for (path, query) in [
            ("/fire/v1/status", None),
            ("/fire/v1/status", Some("slot=chat&intent=balanced")),
            ("/fire/v1/status", Some("tokens=3")),
        ] {
            assert!(check_no_credential_in_address(&with_target(path, query)).is_ok());
        }
        // An opening's offer of sub-protocols is part of where a page puts what it opens.
        let offering = |protocols: &str| {
            let mut opening = with_target("/v1/realtime", Some("model=model.voice"));
            opening.websocket.protocols = Some(protocols.to_owned());
            opening
        };
        for offered in ["realtime, fire_key_00", "x.FIRE%5FKEY%5F00", "fire_ses_00"] {
            let refusal = check_no_credential_in_address(&offering(offered)).unwrap_err();
            assert_eq!(refusal.reason(), Some("CREDENTIAL_IN_URL"), "{offered}");
        }
        assert!(check_no_credential_in_address(&offering("realtime, v2")).is_ok());
    }
}
