// SPDX-License-Identifier: Apache-2.0
//! A live brain has neither credentials nor a configurable network destination.

use std::time::Duration;

use fire_brain::SidecarHandle;
use fire_brain::transport::{
    Body, HttpRequest, HttpResponse, Transport, TransportError, TransportFuture,
};
use fire_net::loopback::{self, LoopbackError, LoopbackLimits, LoopbackMethod, LoopbackRequest};

const PATH: &str = "/v1/chat/completions";

/// One constrained action, explanation included. Refuse unconstrained prompts and
/// bound generation independently of the HTTP body cap and wall-clock deadline.
fn constrained(request: &HttpRequest) -> Result<Vec<u8>, TransportError> {
    let invalid = || TransportError::Unreachable("missing local action schema".to_owned());
    let mut body: serde_json::Value =
        serde_json::from_slice(request.body.as_deref().ok_or_else(invalid)?)
            .map_err(|_| invalid())?;
    let format = &body["response_format"];
    if format["type"] != "json_schema"
        || format["json_schema"]["strict"] != true
        || !format["json_schema"]["schema"].is_object()
    {
        return Err(invalid());
    }
    body["max_tokens"] = serde_json::json!(192);
    serde_json::to_vec(&body).map_err(|_| invalid())
}

/// Only the port Fire just assigned to the child, only the one inference request.
pub(super) struct SidecarHttp(pub(super) u16);

impl SidecarHttp {
    fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        if request.method != "POST" || request.url != format!("http://127.0.0.1:{}{PATH}", self.0) {
            return Err(TransportError::Unreachable(
                "outside this sidecar".to_owned(),
            ));
        }
        let body = constrained(request)?;
        let asked = LoopbackRequest {
            method: LoopbackMethod::Post,
            path: PATH,
            bearer: None,
            content_type: request.header("content-type"),
            accept: request.header("accept"),
            body: &body,
        };
        let limits = LoopbackLimits {
            connect: Duration::from_secs(5),
            total: request.deadline,
            body_bytes: 4 << 20,
        };
        let answer = loopback::ask(self.0, &asked, &limits).map_err(|error| match error {
            LoopbackError::TimedOut => TransportError::Timeout,
            LoopbackError::Closed => TransportError::Closed,
            _ => TransportError::Unreachable("local brain did not answer".to_owned()),
        })?;
        let body = if request.stream {
            Body::Events(crate::transport::events(&String::from_utf8_lossy(
                &answer.body,
            )))
        } else {
            Body::Bytes(answer.body)
        };
        Ok(HttpResponse::new(answer.status, body))
    }
}

impl Transport for SidecarHttp {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        Box::pin(async move { self.exchange(&request) })
    }
}

/// A socket may accept connections before the weights are resident. Check readiness
/// separately from the inference deadline, noticing a failed child immediately.
pub(super) fn ready(handle: &mut SidecarHandle) -> bool {
    let request = LoopbackRequest {
        method: LoopbackMethod::Get,
        path: "/health",
        bearer: None,
        content_type: None,
        accept: None,
        body: &[],
    };
    let limits = LoopbackLimits {
        connect: Duration::from_millis(250),
        total: Duration::from_secs(2),
        body_bytes: 16 << 10,
    };
    while handle.uptime() < fire_brain::local::START_DEADLINE && handle.is_running() {
        if loopback::ask(handle.port(), &request, &limits).is_ok_and(|answer| answer.status == 200)
        {
            return handle.is_running();
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inference_is_bounded_and_always_uses_the_action_schema() {
        let mut body = serde_json::json!({"model": "fixture", "max_tokens": 999_999});
        assert!(constrained(&HttpRequest::post_json(PATH, &body)).is_err());
        body["response_format"] = serde_json::json!({
            "type": "json_schema", "json_schema": {"strict": true, "schema": {"type": "object"}}
        });
        let payload = constrained(&HttpRequest::post_json(PATH, &body)).unwrap();
        let actual: serde_json::Value = serde_json::from_slice(&payload).unwrap();
        assert_eq!(actual["max_tokens"], 192);
        assert_eq!(actual["response_format"], body["response_format"]);
    }

    #[test]
    fn only_a_post_to_the_owned_inference_port_is_allowed() {
        let local = SidecarHttp(1234);
        for url in [
            "https://127.0.0.1:1234/v1/chat/completions",
            "http://localhost:1234/v1/chat/completions",
            "http://127.0.0.1:1235/v1/chat/completions",
            "http://127.0.0.1:1234/other",
            "http://127.0.0.1:1234@example.org/v1/chat/completions",
        ] {
            let mut request = HttpRequest::get(url);
            request.method = "POST".to_string();
            assert!(matches!(
                local.exchange(&request),
                Err(TransportError::Unreachable(_))
            ));
        }
        assert!(
            local
                .exchange(&HttpRequest::get(
                    "http://127.0.0.1:1234/v1/chat/completions"
                ))
                .is_err()
        );
    }
}
