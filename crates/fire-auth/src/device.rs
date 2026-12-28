// SPDX-License-Identifier: Apache-2.0
//! The device authorisation grant (spec F08, D-F08-2 and D-F08-4).
//!
//! The flow that works everywhere: on a server over a connection with no browser, in a container,
//! on a machine whose identity provider will not take a loopback redirect. It is the default for
//! that reason.
//!
//! It is also the phishable one. Someone can start a flow of their own and talk a person into
//! typing *their* code. The mitigations are structural and they are here: the code is shown only
//! inside Fire's own output — this type's debug output does not carry it, nothing writes it to a
//! file, and the command line prints it to the terminal and nowhere else — the scope is one, and
//! the code expires in minutes.

use std::fmt;
use std::time::Duration;

use fire_brain::transport::Transport;
use fire_state::SecretValue;
use fire_types::Timestamp;
use serde_json::Value;

use crate::error::AuthError;
use crate::issuer::Metadata;
use crate::provider::Client;
use crate::token::{TokenSet, body_of, error_code, post_form, refusal, send};

/// How long to wait between two polls when the provider does not say.
pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(5);

/// How much longer to wait after the provider says to slow down.
pub const SLOW_DOWN_STEP: Duration = Duration::from_secs(5);

/// How long a code lives when the provider does not say.
pub const DEFAULT_LIFETIME: Duration = Duration::from_secs(300);

/// A flow that has been started and is waiting for the person.
pub struct DeviceFlow {
    device_code: SecretValue,
    /// The short code the person types. Shown in Fire's own output and nowhere else.
    pub user_code: String,
    /// Where to type it.
    pub verification_uri: String,
    /// Where to type it with the code already filled in, when the provider offers that.
    pub verification_uri_complete: Option<String>,
    /// How long to wait between polls.
    pub interval: Duration,
    /// When the code stops working.
    pub expires_at: Timestamp,
}

// Written by hand and deliberately incomplete: neither code belongs in a debug line.
#[allow(clippy::missing_fields_in_debug)]
impl fmt::Debug for DeviceFlow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Neither code is in here: a debug line ends up in logs.
        f.debug_struct("DeviceFlow")
            .field("verification_uri", &self.verification_uri)
            .field("interval", &self.interval)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

impl DeviceFlow {
    /// Asks the provider for a device code and a user code, as `client`.
    pub async fn begin(
        metadata: &Metadata,
        client: &Client,
        transport: &dyn Transport,
    ) -> Result<Self, AuthError> {
        let Some(endpoint) = metadata.device_authorization_endpoint.as_deref() else {
            return Err(AuthError::Malformed {
                what: "the sign-in service publishes no device endpoint".to_owned(),
            });
        };
        let request = post_form(
            endpoint,
            &[("client_id", client.id()), ("scope", client.scope())],
        );
        let response = send(transport, request).await?;
        if response.status != 200 {
            return Err(refusal(&response));
        }
        Self::read(&body_of(&response))
    }

    /// Reads the device authorisation answer.
    pub fn read(value: &Value) -> Result<Self, AuthError> {
        let text = |name: &str| value.get(name).and_then(Value::as_str);
        let device_code = text("device_code").ok_or_else(|| AuthError::Malformed {
            what: "the answer carries no device code".to_owned(),
        })?;
        let user_code = text("user_code").ok_or_else(|| AuthError::Malformed {
            what: "the answer carries no user code".to_owned(),
        })?;
        let verification_uri = text("verification_uri")
            .or_else(|| text("verification_url"))
            .ok_or_else(|| AuthError::Malformed {
                what: "the answer carries no address to go to".to_owned(),
            })?;
        let seconds = value
            .get("expires_in")
            .and_then(Value::as_i64)
            .unwrap_or_else(|| i64::try_from(DEFAULT_LIFETIME.as_secs()).unwrap_or(300));
        let expires_at = Timestamp::from_unix_millis(
            i64::try_from(Timestamp::now().unix_millis()).unwrap_or(0) + seconds * 1000,
        )
        .unwrap_or_else(Timestamp::now);
        Ok(Self {
            device_code: SecretValue::new(device_code),
            user_code: user_code.to_owned(),
            verification_uri: verification_uri.to_owned(),
            verification_uri_complete: text("verification_uri_complete").map(str::to_owned),
            interval: value
                .get("interval")
                .and_then(Value::as_u64)
                .map_or(DEFAULT_INTERVAL, Duration::from_secs),
            expires_at,
        })
    }

    /// Whether the code is still usable.
    pub fn has_expired(&self) -> bool {
        self.expires_at.unix_millis() <= Timestamp::now().unix_millis()
    }

    /// The address to show: the one with the code already in it, when there is one.
    pub fn address_to_show(&self) -> &str {
        self.verification_uri_complete
            .as_deref()
            .unwrap_or(&self.verification_uri)
    }

    /// Asks once whether the person has finished.
    ///
    /// `Ok(None)` means "not yet, keep waiting"; the interval may have grown because the provider
    /// asked Fire to slow down. `client` is the one the flow was begun with.
    pub async fn poll_once(
        &mut self,
        metadata: &Metadata,
        client: &Client,
        transport: &dyn Transport,
    ) -> Result<Option<TokenSet>, AuthError> {
        if self.has_expired() {
            return Err(AuthError::Expired);
        }
        let request = post_form(
            &metadata.token_endpoint,
            &[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", client.id()),
                ("device_code", self.device_code.expose()),
            ],
        );
        let response = send(transport, request).await?;
        if response.status == 200 {
            return TokenSet::read(&body_of(&response), client.scope()).map(Some);
        }
        match error_code(&response).as_deref() {
            Some("authorization_pending") => Ok(None),
            Some("slow_down") => {
                self.interval += SLOW_DOWN_STEP;
                Ok(None)
            }
            _ => Err(refusal(&response)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::issuer::SCOPE;
    use crate::provider::{AuthConfig, Provider};
    use fire_brain::block_on;
    use fire_brain::transport::{Body, HttpResponse, RecordedTransport};
    use serde_json::json;

    fn metadata() -> Metadata {
        Metadata {
            authorization_endpoint: None,
            device_authorization_endpoint: Some("https://auth.example.invalid/device".to_owned()),
            token_endpoint: "https://auth.example.invalid/token".to_owned(),
            revocation_endpoint: None,
            userinfo_endpoint: None,
        }
    }

    fn rauthy() -> Client {
        AuthConfig::of(Provider::Rauthy).unwrap().client().unwrap()
    }

    fn started() -> Value {
        json!({
            "device_code": "a-device-code",
            "user_code": "WDJB-MJHT",
            "verification_uri": "https://auth.example.invalid/device",
            "verification_uri_complete": "https://auth.example.invalid/device?user_code=WDJB-MJHT",
            "expires_in": 300,
            "interval": 5
        })
    }

    fn error(code: &str) -> HttpResponse {
        HttpResponse::new(400, Body::json(&json!({ "error": code })))
    }

    #[test]
    fn a_flow_is_begun_and_read() {
        let transport = RecordedTransport::answering(HttpResponse::ok_json(&started()));
        let flow = block_on(DeviceFlow::begin(&metadata(), &rauthy(), &transport)).unwrap();
        assert_eq!(flow.user_code, "WDJB-MJHT");
        assert_eq!(flow.interval, Duration::from_secs(5));
        assert!(!flow.has_expired());
        assert!(flow.address_to_show().contains("user_code=WDJB-MJHT"));

        let body = String::from_utf8(transport.last_request().unwrap().body.unwrap()).unwrap();
        assert!(body.contains("client_id=ever-fire"));
        assert!(body.ends_with("scope=fire%3Asetup"), "{body}");
    }

    #[test]
    fn with_ever_id_the_flow_names_its_client_and_asks_for_openid_too() {
        let ever_id = AuthConfig::of(Provider::EverId)
            .unwrap()
            .with_client_id("312345678901234567")
            .unwrap()
            .client()
            .unwrap();
        let transport = RecordedTransport::new();
        transport.push(Ok(HttpResponse::ok_json(&started())));
        transport.push(Ok(HttpResponse::ok_json(&json!({
            "access_token": "an-access-token",
            "expires_in": 3600,
            "scope": "openid email offline_access"
        }))));
        transport.push(Ok(HttpResponse::ok_json(&json!({
            "access_token": "an-access-token",
            "expires_in": 3600,
            "scope": "openid email offline_access profile"
        }))));

        let mut flow = block_on(DeviceFlow::begin(&metadata(), &ever_id, &transport)).unwrap();
        let body = String::from_utf8(transport.requests()[0].body.clone().unwrap()).unwrap();
        assert!(body.contains("client_id=312345678901234567"), "{body}");
        assert!(
            body.ends_with("scope=openid%20email%20offline_access"),
            "{body}"
        );

        let tokens = block_on(flow.poll_once(&metadata(), &ever_id, &transport))
            .unwrap()
            .expect("the person finished");
        assert_eq!(tokens.scope, "openid email offline_access");
        let body = String::from_utf8(transport.requests()[1].body.clone().unwrap()).unwrap();
        assert!(body.contains("client_id=312345678901234567"), "{body}");

        // Anything beyond the three is refused, as Rauthy's one is (D-F08-1).
        assert!(matches!(
            block_on(flow.poll_once(&metadata(), &ever_id, &transport)),
            Err(AuthError::WiderScope { .. })
        ));
    }

    #[test]
    fn the_codes_are_not_in_the_debug_output() {
        let flow = DeviceFlow::read(&started()).unwrap();
        let shown = format!("{flow:?}");
        assert!(!shown.contains("a-device-code"));
        assert!(
            !shown.contains("WDJB-MJHT"),
            "the user code is shown by Fire's own output, not by a debug line"
        );
    }

    #[test]
    fn waiting_slowing_down_declining_and_expiring_each_do_their_own_thing() {
        let transport = RecordedTransport::new();
        transport.push(Ok(error("authorization_pending")));
        transport.push(Ok(error("slow_down")));
        transport.push(Ok(error("authorization_pending")));
        transport.push(Ok(HttpResponse::ok_json(&json!({
            "access_token": "an-access-token",
            "refresh_token": "a-refresh-token",
            "expires_in": 3600,
            "scope": SCOPE
        }))));

        let mut flow = DeviceFlow::read(&started()).unwrap();
        assert!(
            block_on(flow.poll_once(&metadata(), &rauthy(), &transport))
                .unwrap()
                .is_none()
        );
        assert_eq!(flow.interval, Duration::from_secs(5));

        assert!(
            block_on(flow.poll_once(&metadata(), &rauthy(), &transport))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            flow.interval,
            Duration::from_secs(10),
            "the provider asked Fire to slow down"
        );

        assert!(
            block_on(flow.poll_once(&metadata(), &rauthy(), &transport))
                .unwrap()
                .is_none()
        );
        let tokens = block_on(flow.poll_once(&metadata(), &rauthy(), &transport))
            .unwrap()
            .expect("the person finished");
        assert_eq!(tokens.access().expose(), "an-access-token");
        assert_eq!(transport.requests().len(), 4);
    }

    #[test]
    fn a_decline_and_an_expiry_are_their_own_errors() {
        let declined = RecordedTransport::answering(error("access_denied"));
        let mut flow = DeviceFlow::read(&started()).unwrap();
        assert_eq!(
            block_on(flow.poll_once(&metadata(), &rauthy(), &declined)).unwrap_err(),
            AuthError::Denied
        );

        let gone = RecordedTransport::answering(error("expired_token"));
        assert_eq!(
            block_on(flow.poll_once(&metadata(), &rauthy(), &gone)).unwrap_err(),
            AuthError::Expired
        );
    }

    #[test]
    fn a_code_that_has_run_out_is_not_polled_at_all() {
        let mut started = started();
        started["expires_in"] = json!(-1);
        let mut flow = DeviceFlow::read(&started).unwrap();
        assert!(flow.has_expired());
        let transport = RecordedTransport::new();
        assert_eq!(
            block_on(flow.poll_once(&metadata(), &rauthy(), &transport)).unwrap_err(),
            AuthError::Expired
        );
        assert_eq!(transport.requests().len(), 0, "nothing was asked");
    }

    #[test]
    fn a_malformed_answer_is_refused_rather_than_half_read() {
        for missing in [
            json!({ "user_code": "A", "verification_uri": "https://x.invalid" }),
            json!({ "device_code": "A", "verification_uri": "https://x.invalid" }),
            json!({ "device_code": "A", "user_code": "B" }),
        ] {
            assert!(matches!(
                DeviceFlow::read(&missing),
                Err(AuthError::Malformed { .. })
            ));
        }
    }

    #[test]
    fn a_service_with_no_device_endpoint_says_so() {
        let mut metadata = metadata();
        metadata.device_authorization_endpoint = None;
        let transport = RecordedTransport::new();
        assert!(matches!(
            block_on(DeviceFlow::begin(&metadata, &rauthy(), &transport)),
            Err(AuthError::Malformed { .. })
        ));
    }
}
