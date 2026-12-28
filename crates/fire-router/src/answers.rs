// SPDX-License-Identifier: Apache-2.0
//! Honest answers (spec F11, §3.3, D-F11-20, D-F11-21): the reasons a request is not served,
//! as one function from a reason to the document a client is given.
//!
//! Every such answer is Fire's own document, given at once, built from nothing the client
//! sent: a fixed sentence per reason, the class and its number as the control plane has them,
//! and the two members clients of this shape read — `type`, and `param`, which names the
//! field the answer is about or is null.

use fire_types::endpoint::{EndpointErrorBody, EndpointErrorDocument, ErrorType, RefusalReason};

/// One answer of the router's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The HTTP status.
    pub status: u16,
    /// Whether the answer carries a `Retry-After`: the reason will pass by itself.
    pub retry_after: bool,
    /// The document.
    pub document: EndpointErrorDocument,
}

/// A class of the error document: its name, its number, and the `type` it is.
struct Class {
    code: &'static str,
    exit_code: u8,
    kind: ErrorType,
}

const BAD_REQUEST: Class = Class {
    code: "bad_request",
    exit_code: 43,
    kind: ErrorType::InvalidRequestError,
};
const NOT_FOUND: Class = Class {
    code: "not_found",
    exit_code: 44,
    kind: ErrorType::NotFoundError,
};
const OVERLOADED: Class = Class {
    code: "overloaded",
    exit_code: 45,
    kind: ErrorType::ServiceUnavailableError,
};
const ENGINE_UNAVAILABLE: Class = Class {
    code: "engine_unavailable",
    exit_code: 51,
    kind: ErrorType::ServiceUnavailableError,
};
/// A refusal about the state of things (spec F12, D-F12-70): on this plane, a job that has not
/// finished (spec F11, §11.3). Its `type` is the one clients of this shape read for a request
/// they may make again (`AR-F12-M6-3`).
const CONFLICT: Class = Class {
    code: "conflict",
    exit_code: 47,
    kind: ErrorType::InvalidRequestError,
};
const ENGINE_DEGRADED: Class = Class {
    code: "engine_degraded",
    exit_code: 52,
    kind: ErrorType::ServiceUnavailableError,
};

/// The answer for `reason`. `param` is the field of the body the answer is about, for the
/// reasons that are about one.
// One arm per row of the spec's table, in its order: split up, the table would be in pieces.
#[allow(clippy::too_many_lines)]
pub fn refusal(reason: RefusalReason) -> Refusal {
    use RefusalReason as R;
    let (status, class, retry_after, param, message) = match reason {
        R::LengthRequired => (
            400,
            BAD_REQUEST,
            false,
            None,
            "The request does not state the length of its body.",
        ),
        R::BodyTooLarge => (
            413,
            BAD_REQUEST,
            false,
            None,
            "The request's body is longer than this endpoint reads.",
        ),
        R::BodyNotJson => (
            400,
            BAD_REQUEST,
            false,
            None,
            "The request's body is not a JSON object.",
        ),
        R::ModelMissing => (
            400,
            BAD_REQUEST,
            false,
            Some("model"),
            "The request names no model.",
        ),
        R::RouteNotServed => (404, NOT_FOUND, false, None, "This path is not served here."),
        R::ModelNotConfigured => (
            404,
            NOT_FOUND,
            false,
            Some("model"),
            "The model the request names is not one that is set up here.",
        ),
        R::NotConfigured => (
            503,
            ENGINE_UNAVAILABLE,
            false,
            None,
            "Nothing is set up to answer this yet. Run the setup first.",
        ),
        R::NotRunning => (
            503,
            ENGINE_UNAVAILABLE,
            false,
            None,
            "The engine for this model is not running, and will not start by itself.",
        ),
        R::Starting => (
            503,
            ENGINE_UNAVAILABLE,
            true,
            None,
            "The engine for this model is starting. Ask again shortly.",
        ),
        R::Restarting => (
            503,
            ENGINE_UNAVAILABLE,
            true,
            None,
            "The engine for this model ended and is being started again. Ask again shortly.",
        ),
        R::Degraded => (
            503,
            ENGINE_DEGRADED,
            false,
            None,
            "The engine for this model ended too often and is not started again by itself.",
        ),
        R::QueueFull => (
            503,
            OVERLOADED,
            true,
            None,
            "The engine for this model is busy and no more requests can wait. Ask again shortly.",
        ),
        R::UpstreamClosed => (
            502,
            ENGINE_UNAVAILABLE,
            false,
            None,
            "The engine closed the request before it answered.",
        ),
        R::UpstreamTimeout => (
            504,
            ENGINE_UNAVAILABLE,
            false,
            None,
            "The engine did not begin to answer in the time it is given.",
        ),
        R::AdapterNotBuilt => (
            503,
            ENGINE_UNAVAILABLE,
            false,
            None,
            "This build cannot ask this engine in the way its release says it is asked.",
        ),
        R::AdapterConflict => (
            503,
            ENGINE_UNAVAILABLE,
            false,
            None,
            "The release says in two places how this engine is asked, and the two differ.",
        ),
        // ── M6: spec F11 §11.3 ──
        R::ModelDoesNotServeRoute => (
            404,
            NOT_FOUND,
            false,
            Some("model"),
            "The model the request names is set up here and does not serve this route.",
        ),
        R::JobNotFound => (
            404,
            NOT_FOUND,
            false,
            None,
            "There is no job of that id for this key.",
        ),
        R::JobNotDone => (
            409,
            CONFLICT,
            true,
            None,
            "The job has not finished. Ask again shortly.",
        ),
        R::MediaTypeNotAllowed => (
            415,
            BAD_REQUEST,
            false,
            None,
            "This route reads a form, and the request's body is not one.",
        ),
        R::MultipartInvalid => (
            400,
            BAD_REQUEST,
            false,
            None,
            "The request's form cannot be read within the bounds this endpoint keeps.",
        ),
        // The one field Fire refuses a value of is `response_format` (D-F11-45, D-F11-85).
        R::FieldNotSupported => (
            400,
            BAD_REQUEST,
            false,
            Some("response_format"),
            "The request asks for something this endpoint does not offer on this route.",
        ),
        R::MediaFormatNotSupported => (
            415,
            BAD_REQUEST,
            false,
            None,
            "The file is in a format this endpoint cannot convert for the engine.",
        ),
        R::MediaNotDecodable => (
            400,
            BAD_REQUEST,
            false,
            None,
            "The file is not what its own header says it is.",
        ),
        R::MediaTooLarge => (
            413,
            BAD_REQUEST,
            false,
            None,
            "The file is longer or larger than this endpoint converts.",
        ),
        R::Loading => (
            503,
            ENGINE_UNAVAILABLE,
            true,
            None,
            "The model is being loaded. Ask again shortly.",
        ),
        R::LoadFailed => (
            503,
            ENGINE_UNAVAILABLE,
            false,
            None,
            "The model could not be loaded.",
        ),
        R::NoRoom => (
            503,
            OVERLOADED,
            true,
            None,
            "The model cannot be loaded while the models in its way are busy. Ask again shortly.",
        ),
        R::MemoryNotAvailable => (
            503,
            ENGINE_UNAVAILABLE,
            false,
            None,
            "The model cannot be loaded: the memory it needs is not free on this machine.",
        ),
        R::TooManySessions => (
            503,
            OVERLOADED,
            true,
            None,
            "The model holds as many sessions as it can. Ask again shortly.",
        ),
        R::UpstreamInvalid => (
            502,
            ENGINE_UNAVAILABLE,
            false,
            None,
            "The engine's answer was not in the shape its release says it is.",
        ),
        R::AdapterInvalid => (
            503,
            ENGINE_UNAVAILABLE,
            false,
            None,
            "This build cannot use what the release says of how this engine is asked.",
        ),
    };
    Refusal {
        status,
        retry_after,
        document: EndpointErrorDocument {
            error: EndpointErrorBody {
                code: class.code.to_owned(),
                exit_code: class.exit_code,
                message: message.to_owned(),
                reason: Some(reason),
                kind: class.kind,
                param: param.map(str::to_owned),
            },
        },
    }
}

impl Refusal {
    /// The document's bytes, as they are written to a client.
    pub fn body(&self) -> Vec<u8> {
        // A document of fixed strings and two numbers always serialises.
        serde_json::to_vec(&self.document).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every reason of the closed list, with what spec §3.3 and §11.3 say of it.
    const TABLE: [(RefusalReason, u16, &str, bool); 32] = [
        (RefusalReason::LengthRequired, 400, "bad_request", false),
        (RefusalReason::BodyTooLarge, 413, "bad_request", false),
        (RefusalReason::BodyNotJson, 400, "bad_request", false),
        (RefusalReason::ModelMissing, 400, "bad_request", false),
        (RefusalReason::RouteNotServed, 404, "not_found", false),
        (RefusalReason::ModelNotConfigured, 404, "not_found", false),
        (
            RefusalReason::NotConfigured,
            503,
            "engine_unavailable",
            false,
        ),
        (RefusalReason::NotRunning, 503, "engine_unavailable", false),
        (RefusalReason::Starting, 503, "engine_unavailable", true),
        (RefusalReason::Restarting, 503, "engine_unavailable", true),
        (RefusalReason::Degraded, 503, "engine_degraded", false),
        (RefusalReason::QueueFull, 503, "overloaded", true),
        (
            RefusalReason::UpstreamClosed,
            502,
            "engine_unavailable",
            false,
        ),
        (
            RefusalReason::UpstreamTimeout,
            504,
            "engine_unavailable",
            false,
        ),
        (
            RefusalReason::AdapterNotBuilt,
            503,
            "engine_unavailable",
            false,
        ),
        (
            RefusalReason::AdapterConflict,
            503,
            "engine_unavailable",
            false,
        ),
        (
            RefusalReason::ModelDoesNotServeRoute,
            404,
            "not_found",
            false,
        ),
        (RefusalReason::JobNotFound, 404, "not_found", false),
        (RefusalReason::JobNotDone, 409, "conflict", true),
        (
            RefusalReason::MediaTypeNotAllowed,
            415,
            "bad_request",
            false,
        ),
        (RefusalReason::MultipartInvalid, 400, "bad_request", false),
        (RefusalReason::FieldNotSupported, 400, "bad_request", false),
        (
            RefusalReason::MediaFormatNotSupported,
            415,
            "bad_request",
            false,
        ),
        (RefusalReason::MediaNotDecodable, 400, "bad_request", false),
        (RefusalReason::MediaTooLarge, 413, "bad_request", false),
        (RefusalReason::Loading, 503, "engine_unavailable", true),
        (RefusalReason::LoadFailed, 503, "engine_unavailable", false),
        (RefusalReason::NoRoom, 503, "overloaded", true),
        (
            RefusalReason::MemoryNotAvailable,
            503,
            "engine_unavailable",
            false,
        ),
        (RefusalReason::TooManySessions, 503, "overloaded", true),
        (
            RefusalReason::UpstreamInvalid,
            502,
            "engine_unavailable",
            false,
        ),
        (
            RefusalReason::AdapterInvalid,
            503,
            "engine_unavailable",
            false,
        ),
    ];

    #[test]
    fn the_table_holds_every_reason_once() {
        let listed: Vec<RefusalReason> = TABLE.iter().map(|(reason, ..)| *reason).collect();
        assert_eq!(listed, RefusalReason::ALL.to_vec());
        // A job not done is the one refusal of the conflict class on this plane, and its type
        // is the one clients read for a request they may make again (`AR-F12-M6-3`).
        let conflict = refusal(RefusalReason::JobNotDone);
        assert_eq!(conflict.document.error.exit_code, 47);
        assert_eq!(conflict.document.error.kind, ErrorType::InvalidRequestError);
    }

    #[test]
    fn every_reason_is_the_row_of_the_table() {
        for (reason, status, code, retry_after) in TABLE {
            let answer = refusal(reason);
            assert_eq!(answer.status, status, "{reason:?}");
            assert_eq!(answer.document.error.code, code, "{reason:?}");
            assert_eq!(answer.retry_after, retry_after, "{reason:?}");
            assert_eq!(answer.document.error.reason, Some(reason));
            assert!(answer.document.error.message.ends_with('.'), "{reason:?}");
        }
    }

    #[test]
    fn the_document_has_the_two_members_this_plane_adds_and_param_is_always_written() {
        let body = refusal(RefusalReason::ModelNotConfigured).body();
        let document: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(document["error"]["type"], "not_found_error");
        assert_eq!(document["error"]["param"], "model");
        assert_eq!(document["error"]["reason"], "MODEL_NOT_CONFIGURED");
        assert_eq!(document["error"]["exit_code"], 44);

        let body = refusal(RefusalReason::Degraded).body();
        let document: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(document["error"]["type"], "service_unavailable_error");
        assert_eq!(document["error"]["exit_code"], 52);
        assert!(
            document["error"]
                .as_object()
                .unwrap()
                .get("param")
                .is_some_and(serde_json::Value::is_null),
            "written, and null: {document}"
        );
    }

    #[test]
    fn a_message_tells_the_three_things_a_person_can_do_apart() {
        let message = |reason| refusal(reason).document.error.message;
        // Nothing is set up: run the setup. The engine is coming: wait. It will not come by
        // itself: look at it.
        assert!(message(RefusalReason::NotConfigured).contains("setup"));
        assert!(message(RefusalReason::Starting).contains("again shortly"));
        assert!(message(RefusalReason::Restarting).contains("again shortly"));
        assert!(message(RefusalReason::Degraded).contains("not started again"));
        assert!(message(RefusalReason::NotRunning).contains("not start by itself"));
    }
}
