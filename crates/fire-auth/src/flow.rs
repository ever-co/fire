// SPDX-License-Identifier: Apache-2.0
//! The two sign-ins from start to finish, and the one call made right after (spec F08, D-F08-21).
//!
//! [`device`] shows the code, waits the provider's interval between polls and stops at the code's
//! expiry. [`browser`] hands the address to the caller to open, waits for the loopback callback
//! and exchanges the code. Both end with tokens; [`account`] then asks the provider's `userinfo`
//! endpoint whose account they are, so the command can say so and the session can keep the
//! subject — the provider's opaque identifier, and nothing else (D-F08-10).
//!
//! The waiting is the caller's: the loop is handed a `pause`, which the command line points at
//! the clock and a test at nothing, so no test sleeps.

use std::time::Duration;

use fire_brain::transport::{HttpRequest, Transport};
use fire_state::SecretValue;
use serde_json::Value;

use crate::device::DeviceFlow;
use crate::error::AuthError;
use crate::issuer::Metadata;
use crate::loopback::Loopback;
use crate::provider::Client;
use crate::token::{self, TokenSet, body_of, send};

/// How long the browser flow waits for the person to come back.
pub const BROWSER_DEADLINE: Duration = Duration::from_mins(5);

/// Whose account a session is, as the provider's `userinfo` endpoint says it.
///
/// The subject is the provider's opaque identifier, which the session keeps. The e-mail address
/// is shown to the person once, by `fire auth login`, and kept nowhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// The provider's identifier for the account.
    pub subject: String,
    /// The account's e-mail address, when the provider gives one.
    pub email: Option<String>,
}

/// Signs in with the device grant (RFC 8628): asks for a code, hands it to `show`, then polls at
/// the provider's interval — `pause` waits it — until the person has finished, refused, or the
/// code has expired.
pub async fn device(
    metadata: &Metadata,
    client: &Client,
    transport: &dyn Transport,
    show: &mut dyn FnMut(&DeviceFlow),
    pause: &dyn Fn(Duration),
) -> Result<TokenSet, AuthError> {
    let mut flow = DeviceFlow::begin(metadata, client, transport).await?;
    show(&flow);
    loop {
        pause(flow.interval);
        if let Some(tokens) = flow.poll_once(metadata, client, transport).await? {
            return Ok(tokens);
        }
    }
}

/// Signs in with the browser (RFC 8252 loopback, with a proof key): hands the authorization
/// address to `open`, waits up to `deadline` for the callback on `loopback`, and exchanges the
/// code it carried for tokens with the proof key only this process holds.
pub async fn browser(
    metadata: &Metadata,
    client: &Client,
    transport: &dyn Transport,
    loopback: Loopback,
    open: &mut dyn FnMut(&str),
    deadline: Duration,
) -> Result<TokenSet, AuthError> {
    let address = loopback.authorize_url(metadata, client)?;
    let redirect_uri = loopback.redirect_uri();
    open(&address);
    let (code, verifier) = loopback.wait_for_code(deadline)?;
    token::exchange_code(metadata, client, transport, &code, &verifier, &redirect_uri).await
}

/// Asks the provider whose account `access` belongs to.
pub async fn account(
    metadata: &Metadata,
    transport: &dyn Transport,
    access: &SecretValue,
) -> Result<Account, AuthError> {
    let Some(endpoint) = metadata.userinfo_endpoint.as_deref() else {
        return Err(AuthError::Malformed {
            what: "the sign-in service publishes no userinfo endpoint".to_owned(),
        });
    };
    let request = HttpRequest::get(endpoint)
        .with_header("accept", "application/json")
        .with_bearer(access);
    let response = send(transport, request).await?;
    if response.status != 200 {
        return Err(AuthError::Refused {
            reason: format!("userinfo answered with status {}", response.status),
        });
    }
    let value = body_of(&response);
    let text = |name: &str| value.get(name).and_then(Value::as_str).map(str::to_owned);
    let subject =
        text("sub")
            .filter(|sub| !sub.is_empty())
            .ok_or_else(|| AuthError::Malformed {
                what: "the userinfo answer names no account".to_owned(),
            })?;
    Ok(Account {
        subject,
        email: text("email"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{AuthConfig, Provider};
    use fire_brain::block_on;
    use fire_brain::transport::{Body, HttpResponse, RecordedTransport};
    use serde_json::json;
    use std::cell::RefCell;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    fn metadata() -> Metadata {
        Metadata {
            authorization_endpoint: Some("https://auth.example.invalid/authorize".to_owned()),
            device_authorization_endpoint: Some("https://auth.example.invalid/device".to_owned()),
            token_endpoint: "https://auth.example.invalid/token".to_owned(),
            revocation_endpoint: None,
            userinfo_endpoint: Some("https://auth.example.invalid/userinfo".to_owned()),
        }
    }

    fn ever_id() -> Client {
        AuthConfig::of(Provider::EverId)
            .unwrap()
            .with_client_id("312345678901234567")
            .unwrap()
            .client()
            .unwrap()
    }

    fn tokens() -> HttpResponse {
        HttpResponse::ok_json(&json!({
            "access_token": "an-access-token",
            "refresh_token": "a-refresh-token",
            "token_type": "Bearer",
            "expires_in": 43_199,
            "scope": "openid email offline_access"
        }))
    }

    fn pending() -> HttpResponse {
        HttpResponse::new(
            400,
            Body::json(&json!({ "error": "authorization_pending" })),
        )
    }

    #[test]
    fn the_device_grant_shows_the_code_waits_the_interval_and_ends_with_tokens() {
        let transport = RecordedTransport::new();
        transport.push(Ok(HttpResponse::ok_json(&json!({
            "device_code": "a-device-code",
            "user_code": "WDJB-MJHT",
            "verification_uri": "https://auth.example.invalid/device",
            "expires_in": 300,
            "interval": 5
        }))));
        transport.push(Ok(pending()));
        transport.push(Ok(HttpResponse::new(
            400,
            Body::json(&json!({ "error": "slow_down" })),
        )));
        transport.push(Ok(tokens()));

        let mut shown = Vec::new();
        let waited = RefCell::new(Vec::new());
        let signed = block_on(device(
            &metadata(),
            &ever_id(),
            &transport,
            &mut |flow| shown.push(flow.user_code.clone()),
            &|wait| waited.borrow_mut().push(wait.as_secs()),
        ))
        .unwrap();

        assert_eq!(shown, vec!["WDJB-MJHT".to_owned()]);
        assert_eq!(
            *waited.borrow(),
            vec![5, 5, 10],
            "slow_down adds five seconds"
        );
        assert_eq!(signed.refresh_token().unwrap().expose(), "a-refresh-token");
        let first = &transport.requests()[0];
        let form = String::from_utf8(first.body.clone().unwrap()).unwrap();
        assert!(form.contains("client_id=312345678901234567"), "{form}");
        assert!(form.contains("offline_access"), "{form}");
        assert!(!form.contains("client_secret"), "a public client");
    }

    #[test]
    fn a_refusal_while_polling_ends_the_device_grant() {
        let transport = RecordedTransport::new();
        transport.push(Ok(HttpResponse::ok_json(&json!({
            "device_code": "a-device-code",
            "user_code": "WDJB-MJHT",
            "verification_uri": "https://auth.example.invalid/device",
            "interval": 1
        }))));
        transport.push(Ok(HttpResponse::new(
            400,
            Body::json(&json!({ "error": "access_denied" })),
        )));
        let error = block_on(device(
            &metadata(),
            &ever_id(),
            &transport,
            &mut |_| {},
            &|_| {},
        ))
        .unwrap_err();
        assert_eq!(error, AuthError::Denied);
    }

    #[test]
    fn the_browser_flow_opens_the_address_takes_the_callback_and_exchanges_the_code() {
        let transport = RecordedTransport::answering(tokens());
        let loopback = Loopback::bind().unwrap();
        let port = loopback.port();
        let state = loopback.state().to_owned();
        let mut opened = String::new();
        let signed = block_on(browser(
            &metadata(),
            &ever_id(),
            &transport,
            loopback,
            &mut |address| {
                opened = address.to_owned();
                // The person's browser, coming back with a code.
                let state = state.clone();
                std::thread::spawn(move || {
                    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
                    write!(
                        stream,
                        "GET /callback?code=a-code&state={state} HTTP/1.1\r\nHost: x\r\n\r\n"
                    )
                    .unwrap();
                    let mut page = String::new();
                    let _ = stream.read_to_string(&mut page);
                });
            },
            Duration::from_secs(10),
        ))
        .unwrap();

        assert!(opened.starts_with("https://auth.example.invalid/authorize?"));
        assert!(opened.contains("code_challenge_method=S256"));
        assert!(signed.refresh_token().is_some());
        let exchange = transport.last_request().unwrap();
        let form = String::from_utf8(exchange.body.unwrap()).unwrap();
        assert!(form.contains("grant_type=authorization_code"), "{form}");
        assert!(form.contains("code=a-code"), "{form}");
        assert!(form.contains("code_verifier="), "{form}");
        assert!(
            form.contains(&format!("127.0.0.1%3A{port}%2Fcallback")),
            "the redirect the code was issued for: {form}"
        );
    }

    #[test]
    fn userinfo_names_the_account_with_the_bearer_and_nothing_more() {
        let transport = RecordedTransport::answering(HttpResponse::ok_json(&json!({
            "sub": "402799682364901856",
            "email": "person@example.invalid",
            "email_verified": true
        })));
        let found = block_on(account(
            &metadata(),
            &transport,
            &SecretValue::new("an-access-token"),
        ))
        .unwrap();
        assert_eq!(found.subject, "402799682364901856");
        assert_eq!(found.email.as_deref(), Some("person@example.invalid"));
        let request = transport.last_request().unwrap();
        assert_eq!(request.method, "GET");
        assert_eq!(request.url, "https://auth.example.invalid/userinfo");
        assert_eq!(
            request.header("authorization"),
            Some("Bearer an-access-token")
        );
    }

    #[test]
    fn userinfo_without_a_subject_or_an_endpoint_is_refused() {
        let transport = RecordedTransport::answering(HttpResponse::ok_json(&json!({})));
        let token = SecretValue::new("t");
        assert!(matches!(
            block_on(account(&metadata(), &transport, &token)),
            Err(AuthError::Malformed { .. })
        ));
        let mut none = metadata();
        none.userinfo_endpoint = None;
        assert!(matches!(
            block_on(account(&none, &transport, &token)),
            Err(AuthError::Malformed { .. })
        ));
        let refused = RecordedTransport::answering(HttpResponse::new(401, Body::text("")));
        assert!(matches!(
            block_on(account(&metadata(), &refused, &token)),
            Err(AuthError::Refused { .. })
        ));
    }
}
