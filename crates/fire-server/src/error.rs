// SPDX-License-Identifier: Apache-2.0
//! Refusals: one error document, the command line's own (spec F12, D-F12-19).
//!
//! The server fails closed and says why. "Why" is three things a client can rely on: a **class**
//! with one name and one number (the number is what a `fire` command that ran into the same
//! failure exits with), a **reason** that names the exact cause in capitals, and a fixed sentence
//! for a person. No message here is built from anything a client sent, so no refusal can carry a
//! token back out (D-F12-13).
//!
//! A failure inside a resource keeps the class and the sentence the matching command gives it:
//! the mapping from the M1 crates' errors below is the one `fire-cli` applies, and a test that
//! runs the binary compares the two documents (A-F12-17).

use std::borrow::Cow;

use fire_brain::KnowledgeError;
use fire_kb::KbError;
use fire_probe::ProbeError;
use fire_state::StateError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The class of a failure: the `code` of the error document, and its `exit_code`.
///
/// One name means one number, everywhere in Fire. The numbers below 40 are the command line's
/// (spec F15, D-F15-4); 41 to 46 are the ones this spec names in the range F15 reserved for the
/// server. 40 stays unnamed: "the server could not be reached" is something only a client can say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorClass {
    /// An unexpected failure.
    Failed,
    /// The request asks for something that cannot be done as asked.
    Usage,
    /// There is no state root where one is needed.
    StateNotInitialised,
    /// Another process holds the single-writer lock.
    StateLocked,
    /// The state root was written by a newer Fire, or a file in it is corrupt.
    StateUnsupported,
    /// The state root cannot be read with this process's rights, or a secret file is readable
    /// by others.
    PermissionDenied,
    /// Not available on this system yet.
    UnsupportedPlatform,
    /// The run stopped before its first effect: the approval does not cover its list (spec F15,
    /// D-F15-13). A writing route keeps the command's code (D-F12-70).
    ApprovalNeeded,
    /// No knowledge base has been synced.
    KbNotSynced,
    /// A knowledge-base release was refused.
    KbIntegrity,
    /// The knowledge base could not be read or fetched.
    KbUnavailable,
    /// The request carries no token this route accepts.
    Unauthorised,
    /// The request came through a host name or from a page this server does not answer.
    Forbidden,
    /// The request is not one this server serves.
    BadRequest,
    /// There is no such path.
    NotFound,
    /// The server is at one of its limits.
    Overloaded,
    /// `fire serve` could not listen.
    ListenFailed,
    /// The request cannot be carried out with things as they are now: another operation is
    /// carried, a key was used for another request, a run is not in a state that takes it
    /// (D-F12-70).
    Conflict,
}

impl ErrorClass {
    /// Every class, for tests and for the OpenAPI document.
    pub const ALL: [Self; 18] = [
        Self::Failed,
        Self::Usage,
        Self::StateNotInitialised,
        Self::StateLocked,
        Self::StateUnsupported,
        Self::PermissionDenied,
        Self::UnsupportedPlatform,
        Self::ApprovalNeeded,
        Self::KbNotSynced,
        Self::KbIntegrity,
        Self::KbUnavailable,
        Self::Unauthorised,
        Self::Forbidden,
        Self::BadRequest,
        Self::NotFound,
        Self::Overloaded,
        Self::ListenFailed,
        Self::Conflict,
    ];

    /// The name used as `error.code`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::Usage => "usage",
            Self::StateNotInitialised => "state_not_initialised",
            Self::StateLocked => "state_locked",
            Self::StateUnsupported => "state_unsupported",
            Self::PermissionDenied => "permission_denied",
            Self::UnsupportedPlatform => "unsupported_platform",
            Self::ApprovalNeeded => "approval_needed",
            Self::KbNotSynced => "kb_not_synced",
            Self::KbIntegrity => "kb_integrity",
            Self::KbUnavailable => "kb_unavailable",
            Self::Unauthorised => "unauthorised",
            Self::Forbidden => "forbidden",
            Self::BadRequest => "bad_request",
            Self::NotFound => "not_found",
            Self::Overloaded => "overloaded",
            Self::ListenFailed => "listen_failed",
            Self::Conflict => "conflict",
        }
    }

    /// The number used as `error.exit_code`.
    pub const fn number(self) -> u8 {
        match self {
            Self::Failed => 1,
            Self::Usage => 2,
            Self::StateNotInitialised => 3,
            Self::StateLocked => 4,
            Self::StateUnsupported => 5,
            Self::PermissionDenied => 6,
            Self::UnsupportedPlatform => 7,
            Self::ApprovalNeeded => 16,
            Self::KbNotSynced => 20,
            Self::KbIntegrity => 21,
            Self::KbUnavailable => 22,
            Self::Unauthorised => 41,
            Self::Forbidden => 42,
            Self::BadRequest => 43,
            Self::NotFound => 44,
            Self::Overloaded => 45,
            Self::ListenFailed => 46,
            Self::Conflict => 47,
        }
    }

    /// The HTTP status a failure of this class is answered with when its reason does not name a
    /// more exact one.
    const fn status(self) -> u16 {
        match self {
            Self::Usage | Self::BadRequest => 400,
            Self::Unauthorised => 401,
            Self::Forbidden => 403,
            Self::NotFound => 404,
            // The resource cannot be given while the state root is as it is; nothing is wrong
            // with the request, and repeating it after `fire kb sync` or `fire state init` works.
            Self::StateNotInitialised
            | Self::StateLocked
            | Self::KbNotSynced
            | Self::ApprovalNeeded
            | Self::Conflict => 409,
            Self::UnsupportedPlatform => 501,
            Self::KbUnavailable | Self::Overloaded => 503,
            Self::Failed
            | Self::StateUnsupported
            | Self::PermissionDenied
            | Self::KbIntegrity
            | Self::ListenFailed => 500,
        }
    }
}

/// The exact cause of a refusal this server makes itself: the `reason` of the error document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reason {
    /// The `Host` header is not the bound address and port.
    HostNotAllowed,
    /// The request came from another origin.
    OriginNotAllowed,
    /// The request line or a header cannot be read.
    MalformedRequest,
    /// The request's address carries something shaped like a credential.
    CredentialInUrl,
    /// The path exists and does not answer this method.
    MethodNotAllowed,
    /// The route takes no query parameter.
    QueryNotAllowed,
    /// A query parameter is missing, repeated, unknown, or has a value the route does not take.
    QueryInvalid,
    /// The query names a model the release in use does not hold.
    ModelNotInCatalog,
    /// The request declares a body larger than the server reads.
    BodyTooLarge,
    /// The request line and headers do not fit the buffer, or there are too many header lines.
    HeadersTooLarge,
    /// The request is not HTTP/1.0 or HTTP/1.1.
    VersionNotSupported,
    /// The header block did not arrive in time.
    RequestTimeout,
    /// Every connection slot is in use.
    TooManyConnections,
    /// Every stream slot is in use.
    TooManyStreams,
    /// The settings name an address that is not the loopback address.
    NotLoopback,
    /// The port is taken.
    AddressInUse,
    /// The socket could not be bound for another reason.
    BindFailed,
    /// A writing route was sent no `Content-Length` (D-F12-56, check 9w).
    LengthRequired,
    /// A writing route was sent a body that is not `application/json` (check 11w).
    MediaTypeNotAllowed,
    /// The body does not read as the route's own closed type (check 13w).
    BodyInvalid,
    /// A route that creates something was sent no `Idempotency-Key` (D-F12-61).
    IdempotencyKeyRequired,
    /// The `Idempotency-Key` is not 16 to 64 characters of `A-Z a-z 0-9 _ -`, or was sent twice.
    IdempotencyKeyInvalid,
    /// A run names a workload the release does not define (D-F12-70).
    WorkloadNotDefined,
    /// A run, or the judged catalog, names a device the saved profile does not have, or one no
    /// rule of the release claims (D-F12-80).
    DeviceRefused,
    /// Another long operation, or a run, is being carried (D-F12-62).
    OperationInProgress,
    /// The `Idempotency-Key` was used before for another request (D-F12-61).
    IdempotencyKeyReused,
    /// The run was approved before, with another digest, grant, consents or restart choice.
    AlreadyApproved,
    /// The run is not in a state that takes this command (D-F12-63).
    RunNotInState,
    /// The brain cannot be selected on this machine as it is (D-F12-63).
    BrainNotReady,
    /// No model of that id is set up: the residency routes' refusal (D-F12-102).
    ModelNotConfigured,
    /// The extra address an attachment names is not one the extra listener may take (spec
    /// F19, D-F19-22).
    ExtraAddressRefused,
    /// The controller asked for the metrics or the telemetry, and the attachment does not give
    /// them to it (spec F19, D-F19-24).
    TelemetryNotShared,
}

impl Reason {
    /// Every reason, for tests and for the OpenAPI document.
    pub const ALL: [Self; 32] = [
        Self::HostNotAllowed,
        Self::OriginNotAllowed,
        Self::MalformedRequest,
        Self::CredentialInUrl,
        Self::MethodNotAllowed,
        Self::QueryNotAllowed,
        Self::QueryInvalid,
        Self::ModelNotInCatalog,
        Self::BodyTooLarge,
        Self::HeadersTooLarge,
        Self::VersionNotSupported,
        Self::RequestTimeout,
        Self::TooManyConnections,
        Self::TooManyStreams,
        Self::NotLoopback,
        Self::AddressInUse,
        Self::BindFailed,
        Self::LengthRequired,
        Self::MediaTypeNotAllowed,
        Self::BodyInvalid,
        Self::IdempotencyKeyRequired,
        Self::IdempotencyKeyInvalid,
        Self::WorkloadNotDefined,
        Self::DeviceRefused,
        Self::OperationInProgress,
        Self::IdempotencyKeyReused,
        Self::AlreadyApproved,
        Self::RunNotInState,
        Self::BrainNotReady,
        Self::ModelNotConfigured,
        Self::ExtraAddressRefused,
        Self::TelemetryNotShared,
    ];

    /// The stable code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::HostNotAllowed => "HOST_NOT_ALLOWED",
            Self::OriginNotAllowed => "ORIGIN_NOT_ALLOWED",
            Self::MalformedRequest => "MALFORMED_REQUEST",
            Self::CredentialInUrl => "CREDENTIAL_IN_URL",
            Self::MethodNotAllowed => "METHOD_NOT_ALLOWED",
            Self::QueryNotAllowed => "QUERY_NOT_ALLOWED",
            Self::QueryInvalid => "QUERY_INVALID",
            Self::ModelNotInCatalog => "MODEL_NOT_IN_CATALOG",
            Self::BodyTooLarge => "BODY_TOO_LARGE",
            Self::HeadersTooLarge => "HEADERS_TOO_LARGE",
            Self::VersionNotSupported => "VERSION_NOT_SUPPORTED",
            Self::RequestTimeout => "REQUEST_TIMEOUT",
            Self::TooManyConnections => "TOO_MANY_CONNECTIONS",
            Self::TooManyStreams => "TOO_MANY_STREAMS",
            Self::NotLoopback => "NOT_LOOPBACK",
            Self::AddressInUse => "ADDRESS_IN_USE",
            Self::BindFailed => "BIND_FAILED",
            Self::LengthRequired => "LENGTH_REQUIRED",
            Self::MediaTypeNotAllowed => "MEDIA_TYPE_NOT_ALLOWED",
            Self::BodyInvalid => "BODY_INVALID",
            Self::IdempotencyKeyRequired => "IDEMPOTENCY_KEY_REQUIRED",
            Self::IdempotencyKeyInvalid => "IDEMPOTENCY_KEY_INVALID",
            Self::WorkloadNotDefined => "WORKLOAD_NOT_DEFINED",
            Self::DeviceRefused => "DEVICE_REFUSED",
            Self::OperationInProgress => "OPERATION_IN_PROGRESS",
            Self::IdempotencyKeyReused => "IDEMPOTENCY_KEY_REUSED",
            Self::AlreadyApproved => "ALREADY_APPROVED",
            Self::RunNotInState => "RUN_NOT_IN_STATE",
            Self::BrainNotReady => "BRAIN_NOT_READY",
            Self::ModelNotConfigured => "MODEL_NOT_CONFIGURED",
            Self::ExtraAddressRefused => "EXTRA_ADDRESS_REFUSED",
            Self::TelemetryNotShared => "TELEMETRY_NOT_SHARED",
        }
    }

    /// Whether only a server with a `Host` gives this reason: the description of a server
    /// without one does not list it (D-F12-73).
    pub const fn of_writing(self) -> bool {
        matches!(
            self,
            Self::LengthRequired
                | Self::MediaTypeNotAllowed
                | Self::BodyInvalid
                | Self::IdempotencyKeyRequired
                | Self::IdempotencyKeyInvalid
                | Self::WorkloadNotDefined
                | Self::OperationInProgress
                | Self::IdempotencyKeyReused
                | Self::AlreadyApproved
                | Self::RunNotInState
                | Self::BrainNotReady
                | Self::ModelNotConfigured
                | Self::ExtraAddressRefused
        )
    }

    /// The class a refusal for this reason belongs to.
    pub const fn class(self) -> ErrorClass {
        match self {
            Self::HostNotAllowed | Self::OriginNotAllowed | Self::TelemetryNotShared => {
                ErrorClass::Forbidden
            }
            Self::MalformedRequest
            | Self::CredentialInUrl
            | Self::MethodNotAllowed
            | Self::QueryNotAllowed
            | Self::QueryInvalid
            | Self::BodyTooLarge
            | Self::HeadersTooLarge
            | Self::VersionNotSupported
            | Self::LengthRequired
            | Self::MediaTypeNotAllowed
            | Self::BodyInvalid
            | Self::IdempotencyKeyRequired
            | Self::IdempotencyKeyInvalid
            | Self::WorkloadNotDefined
            | Self::DeviceRefused
            | Self::ExtraAddressRefused => ErrorClass::BadRequest,
            Self::ModelNotInCatalog | Self::ModelNotConfigured => ErrorClass::NotFound,
            Self::RequestTimeout | Self::TooManyConnections | Self::TooManyStreams => {
                ErrorClass::Overloaded
            }
            Self::NotLoopback | Self::AddressInUse | Self::BindFailed => ErrorClass::ListenFailed,
            Self::OperationInProgress
            | Self::IdempotencyKeyReused
            | Self::AlreadyApproved
            | Self::RunNotInState
            | Self::BrainNotReady => ErrorClass::Conflict,
        }
    }

    /// The HTTP status a refusal for this reason is answered with.
    const fn status(self) -> u16 {
        match self {
            Self::HostNotAllowed | Self::OriginNotAllowed | Self::TelemetryNotShared => 403,
            Self::MalformedRequest
            | Self::CredentialInUrl
            | Self::QueryNotAllowed
            | Self::QueryInvalid
            | Self::LengthRequired
            | Self::BodyInvalid
            | Self::IdempotencyKeyRequired
            | Self::IdempotencyKeyInvalid
            | Self::WorkloadNotDefined
            | Self::DeviceRefused
            | Self::ExtraAddressRefused => 400,
            Self::MediaTypeNotAllowed => 415,
            Self::OperationInProgress
            | Self::IdempotencyKeyReused
            | Self::AlreadyApproved
            | Self::RunNotInState
            | Self::BrainNotReady => 409,
            Self::ModelNotInCatalog | Self::ModelNotConfigured => 404,
            Self::MethodNotAllowed => 405,
            Self::BodyTooLarge => 413,
            Self::HeadersTooLarge => 431,
            Self::VersionNotSupported => 505,
            Self::RequestTimeout => 408,
            Self::TooManyConnections | Self::TooManyStreams => 503,
            Self::NotLoopback | Self::AddressInUse | Self::BindFailed => 500,
        }
    }

    /// The sentence for a person. Fixed: nothing a client sent is ever part of it.
    const fn message(self) -> &'static str {
        match self {
            Self::HostNotAllowed => {
                "this server answers only requests addressed to its own loopback address and port"
            }
            Self::OriginNotAllowed => {
                "this server does not answer requests made by a page of another origin"
            }
            Self::MalformedRequest => "the request cannot be read as HTTP/1.1",
            Self::CredentialInUrl => {
                "a credential was sent in the request's address; this server accepts one only in \
                 the Authorization header, so treat that credential as exposed"
            }
            Self::MethodNotAllowed => {
                "this path does not answer that method; every resource is read-only in this \
                 milestone"
            }
            Self::QueryNotAllowed => "this path takes no query parameter",
            Self::QueryInvalid => {
                "a query parameter is missing, repeated or unknown, or has a value this path \
                 does not take"
            }
            Self::ModelNotInCatalog => {
                "the release in use holds no model with the id the query names"
            }
            Self::ModelNotConfigured => {
                "no model with that id is set up on this machine; `GET /fire/v1/residency` lists \
                 those that are"
            }
            Self::TelemetryNotShared => {
                "the attachment does not give the controller this machine's metrics and telemetry \
                 (`telemetry_to_controller: false`)"
            }
            Self::ExtraAddressRefused => {
                "the extra address is not one of a private network (10/8, 172.16/12, 192.168/16, \
                 100.64/10, fc00::/7) or a loopback address other than 127.0.0.1, its port is \
                 below 1024, or a host name is not a lower-case DNS name"
            }
            Self::BodyTooLarge => {
                "the request declares a body, and this server reads none in this milestone"
            }
            Self::HeadersTooLarge => {
                "the request line and headers are larger than this server reads"
            }
            Self::VersionNotSupported => "this server speaks HTTP/1.1 only",
            Self::RequestTimeout => "the request did not arrive in time",
            Self::TooManyConnections => "the server is serving as many connections as it allows",
            Self::TooManyStreams => "the server is serving as many event streams as it allows",
            Self::NotLoopback => {
                "the settings name a listening address that is not the loopback address, and \
                 this version of Fire listens on the loopback address only"
            }
            Self::AddressInUse => "the port is already in use",
            Self::BindFailed => "the loopback address could not be bound",
            Self::LengthRequired => {
                "a request to this path states its body's length in `Content-Length`, `0` when it \
                 sends none"
            }
            Self::MediaTypeNotAllowed => {
                "a body sent to this path is `application/json`, with at most `; charset=utf-8`"
            }
            Self::BodyInvalid => "the body is not the document this path takes",
            Self::IdempotencyKeyRequired => {
                "a request that creates something carries an `Idempotency-Key` header"
            }
            Self::IdempotencyKeyInvalid => {
                "an `Idempotency-Key` is one header of 16 to 64 characters of A-Z, a-z, 0-9, `_` \
                 and `-`"
            }
            Self::WorkloadNotDefined => {
                "the release of the knowledge base in use defines no workload by that id"
            }
            Self::DeviceRefused => {
                "the saved machine profile has no device by that id that a plan can be made for"
            }
            Self::OperationInProgress => {
                "another operation is being carried out on this machine; it is named in `holder`"
            }
            Self::IdempotencyKeyReused => {
                "this `Idempotency-Key` was used before for another request"
            }
            Self::AlreadyApproved => {
                "the run was approved before, with another digest, grant, consent or restart \
                 choice"
            }
            Self::RunNotInState => {
                "the run is not in a state that takes this command; read it again"
            }
            Self::BrainNotReady => {
                "that brain cannot be used on this machine as it is: it is below the brain's \
                 minimum, or needs a key or a sign-in it does not have"
            }
        }
    }
}

/// One failure, ready to be answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    class: ErrorClass,
    status: u16,
    message: Cow<'static, str>,
    reason: Option<&'static str>,
    holder_pid: Option<u32>,
    holder: Option<String>,
}

impl ApiError {
    /// A refusal the server makes itself, for one of its own reasons.
    pub const fn refused(reason: Reason) -> Self {
        Self {
            class: reason.class(),
            status: reason.status(),
            message: Cow::Borrowed(reason.message()),
            reason: Some(reason.code()),
            holder_pid: None,
            holder: None,
        }
    }

    /// The one answer to a request without a token its route accepts (D-F12-11).
    ///
    /// It has no reason on purpose: a missing token, a wrong one, an expired one and one of the
    /// wrong kind are told apart nowhere.
    pub const fn unauthorised() -> Self {
        Self {
            class: ErrorClass::Unauthorised,
            status: 401,
            message: Cow::Borrowed("this request is not authorised"),
            reason: None,
            holder_pid: None,
            holder: None,
        }
    }

    /// There is no such path.
    pub const fn not_found() -> Self {
        Self {
            class: ErrorClass::NotFound,
            status: 404,
            message: Cow::Borrowed("there is no such path"),
            reason: None,
            holder_pid: None,
            holder: None,
        }
    }

    /// A failure nobody planned for. The sentence is fixed: what went wrong inside the server is
    /// not a caller's to read.
    pub const fn failed() -> Self {
        Self {
            class: ErrorClass::Failed,
            status: 500,
            message: Cow::Borrowed("the server failed to answer this request"),
            reason: None,
            holder_pid: None,
            holder: None,
        }
    }

    /// A failure of a named class with the sentence of the crate that reported it.
    pub fn of(class: ErrorClass, message: impl Into<String>) -> Self {
        Self {
            class,
            status: class.status(),
            message: Cow::Owned(message.into()),
            reason: None,
            holder_pid: None,
            holder: None,
        }
    }

    /// The same failure with another sentence: the one its owner gives it on this build.
    #[must_use]
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = Cow::Owned(message.into());
        self
    }

    /// The same failure with a reason code of the crate that reported it.
    #[must_use]
    pub const fn with_reason(mut self, reason: Option<&'static str>) -> Self {
        self.reason = reason;
        self
    }

    /// The same failure naming the process that holds the single-writer lock.
    #[must_use]
    pub const fn with_holder_pid(mut self, pid: Option<u32>) -> Self {
        self.holder_pid = pid;
        self
    }

    /// The same failure naming the operation or the run that holds the machine: an `op_id` or
    /// a `run_id` (D-F12-62).
    #[must_use]
    pub fn with_holder(mut self, holder: impl std::fmt::Display) -> Self {
        self.holder = Some(holder.to_string());
        self
    }

    /// The operation or run that holds the machine, for [`ErrorClass::Conflict`].
    pub fn holder(&self) -> Option<&str> {
        self.holder.as_deref()
    }

    /// The class.
    pub const fn class(&self) -> ErrorClass {
        self.class
    }

    /// The HTTP status.
    pub const fn status(&self) -> u16 {
        self.status
    }

    /// The sentence for a person.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The reason code, when there is one.
    pub const fn reason(&self) -> Option<&'static str> {
        self.reason
    }

    /// The process that holds the lock, for [`ErrorClass::StateLocked`].
    pub const fn holder_pid(&self) -> Option<u32> {
        self.holder_pid
    }

    /// The document this failure is answered with.
    pub fn document(&self) -> ErrorDocument {
        ErrorDocument {
            error: ErrorBody {
                code: self.class.name().to_owned(),
                exit_code: self.class.number(),
                message: self.message.clone().into_owned(),
                holder_pid: self.holder_pid,
                holder: self.holder.clone(),
                reason: self.reason.map(str::to_owned),
            },
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ApiError {}

/// The body of every refusal: the document `fire --json` prints for a failure (spec F15,
/// D-F15-3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorDocument {
    /// The failure.
    pub error: ErrorBody,
}

/// What went wrong.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorBody {
    /// The class of the failure: one name, one number.
    pub code: String,
    /// What a `fire` command that ran into this failure exits with.
    pub exit_code: u8,
    /// One sentence for a person.
    pub message: String,
    /// The process that holds the single-writer lock, when the class is `state_locked`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder_pid: Option<u32>,
    /// The operation (`op_…`) or the run (`run_…`) that holds the machine, when the class is
    /// `conflict` and the reason is `OPERATION_IN_PROGRESS` (D-F12-62).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    /// The stable code of the exact cause, in capitals, when the class has more than one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

// The three mappings below are the ones `fire-cli` applies in `exit.rs` and in its commands. They
// are written a second time here because a library cannot depend on the binary; the test that
// runs the binary and compares the two error documents is what keeps them one mapping (A-F12-17),
// until the commands print this crate's documents themselves.

impl From<StateError> for ApiError {
    fn from(error: StateError) -> Self {
        let class = match &error {
            StateError::Locked { .. } => ErrorClass::StateLocked,
            StateError::NotInitialised { .. } => ErrorClass::StateNotInitialised,
            StateError::NewerLayout { .. }
            | StateError::NewerSchema { .. }
            | StateError::Corrupt { .. } => ErrorClass::StateUnsupported,
            StateError::Unsupported { .. } => ErrorClass::UnsupportedPlatform,
            StateError::InsecurePermissions { .. } => ErrorClass::PermissionDenied,
            StateError::NoRoot { .. } => ErrorClass::Usage,
            other if other.is_permission_denied() => ErrorClass::PermissionDenied,
            _ => ErrorClass::Failed,
        };
        let holder_pid = match &error {
            StateError::Locked { pid, .. } => *pid,
            _ => None,
        };
        let mut mapped = Self::of(class, error.to_string());
        mapped.holder_pid = holder_pid;
        mapped
    }
}

impl From<KbError> for ApiError {
    fn from(error: KbError) -> Self {
        // A state failure keeps its own class: "the root is locked" is the same answer whichever
        // resource ran into it.
        if let KbError::State(state) = error {
            return Self::from(state);
        }
        let class = match &error {
            KbError::Rejected(_) => ErrorClass::KbIntegrity,
            KbError::NotSynced | KbError::Tier { .. } => ErrorClass::KbNotSynced,
            // A build that trusts no key for its channel is "unavailable" too, and never the
            // caller's mistake: nothing that was sent is wrong. The reason code is what lets a
            // view tell "this build cannot use this channel" from "the source was not reached".
            KbError::Unavailable { .. } | KbError::NoTrustedKeys { .. } => {
                ErrorClass::KbUnavailable
            }
            KbError::Usage(_) => ErrorClass::Usage,
            KbError::Io { source, .. } if source.kind() == std::io::ErrorKind::PermissionDenied => {
                ErrorClass::PermissionDenied
            }
            KbError::Io { .. } | KbError::State(_) => ErrorClass::Failed,
        };
        let class = if error.reason_code() == Some("TRANSPORT_UNAVAILABLE") {
            ErrorClass::KbUnavailable
        } else {
            class
        };
        Self::of(class, error.to_string()).with_reason(error.reason_code())
    }
}

impl From<ProbeError> for ApiError {
    fn from(error: ProbeError) -> Self {
        let class = match &error {
            ProbeError::InvalidScanSpec { .. } => ErrorClass::Usage,
            ProbeError::Translated => ErrorClass::UnsupportedPlatform,
            ProbeError::Output { .. } => ErrorClass::Failed,
        };
        Self::of(class, error.to_string())
    }
}

impl From<KnowledgeError> for ApiError {
    /// A brain catalogue that cannot be read is the knowledge base being unavailable, which is
    /// how `fire brain list` reports it.
    fn from(error: KnowledgeError) -> Self {
        Self::of(ErrorClass::KbUnavailable, error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn no_two_classes_share_a_name_or_a_number() {
        let names: BTreeSet<_> = ErrorClass::ALL.iter().map(|class| class.name()).collect();
        let numbers: BTreeSet<_> = ErrorClass::ALL.iter().map(|class| class.number()).collect();
        assert_eq!(names.len(), ErrorClass::ALL.len());
        assert_eq!(numbers.len(), ErrorClass::ALL.len());
    }

    #[test]
    fn the_server_classes_take_the_numbers_the_command_line_reserved() {
        let table = [
            (ErrorClass::Unauthorised, 41, "unauthorised", 401),
            (ErrorClass::Forbidden, 42, "forbidden", 403),
            (ErrorClass::BadRequest, 43, "bad_request", 400),
            (ErrorClass::NotFound, 44, "not_found", 404),
            (ErrorClass::Overloaded, 45, "overloaded", 503),
            (ErrorClass::ListenFailed, 46, "listen_failed", 500),
            (ErrorClass::Conflict, 47, "conflict", 409),
        ];
        for (class, number, name, status) in table {
            assert_eq!(class.number(), number);
            assert_eq!(class.name(), name);
            assert_eq!(class.status(), status);
            assert!((41..=49).contains(&class.number()));
        }
    }

    #[test]
    fn the_command_line_classes_keep_their_numbers() {
        let table = [
            (ErrorClass::Failed, 1, "failed"),
            (ErrorClass::Usage, 2, "usage"),
            (ErrorClass::StateNotInitialised, 3, "state_not_initialised"),
            (ErrorClass::StateLocked, 4, "state_locked"),
            (ErrorClass::StateUnsupported, 5, "state_unsupported"),
            (ErrorClass::PermissionDenied, 6, "permission_denied"),
            (ErrorClass::UnsupportedPlatform, 7, "unsupported_platform"),
            (ErrorClass::ApprovalNeeded, 16, "approval_needed"),
            (ErrorClass::KbNotSynced, 20, "kb_not_synced"),
            (ErrorClass::KbIntegrity, 21, "kb_integrity"),
            (ErrorClass::KbUnavailable, 22, "kb_unavailable"),
        ];
        for (class, number, name) in table {
            assert_eq!(class.number(), number);
            assert_eq!(class.name(), name);
        }
    }

    #[test]
    fn no_two_reasons_share_a_code_and_each_has_its_status() {
        let codes: BTreeSet<_> = Reason::ALL.iter().map(|reason| reason.code()).collect();
        assert_eq!(codes.len(), Reason::ALL.len());
        let table = [
            (Reason::HostNotAllowed, 403),
            (Reason::OriginNotAllowed, 403),
            (Reason::MalformedRequest, 400),
            (Reason::CredentialInUrl, 400),
            (Reason::QueryNotAllowed, 400),
            (Reason::QueryInvalid, 400),
            (Reason::ModelNotInCatalog, 404),
            (Reason::MethodNotAllowed, 405),
            (Reason::BodyTooLarge, 413),
            (Reason::HeadersTooLarge, 431),
            (Reason::VersionNotSupported, 505),
            (Reason::RequestTimeout, 408),
            (Reason::TooManyConnections, 503),
            (Reason::TooManyStreams, 503),
            (Reason::LengthRequired, 400),
            (Reason::MediaTypeNotAllowed, 415),
            (Reason::BodyInvalid, 400),
            (Reason::IdempotencyKeyRequired, 400),
            (Reason::IdempotencyKeyInvalid, 400),
            (Reason::WorkloadNotDefined, 400),
            (Reason::DeviceRefused, 400),
            (Reason::OperationInProgress, 409),
            (Reason::IdempotencyKeyReused, 409),
            (Reason::AlreadyApproved, 409),
            (Reason::RunNotInState, 409),
            (Reason::BrainNotReady, 409),
            (Reason::ModelNotConfigured, 404),
        ];
        for (reason, status) in table {
            assert_eq!(ApiError::refused(reason).status(), status, "{reason:?}");
        }
    }

    #[test]
    fn a_refusal_is_the_command_lines_error_document() {
        let document = ApiError::refused(Reason::HostNotAllowed).document();
        let json = serde_json::to_value(&document).unwrap();
        assert_eq!(json["error"]["code"], "forbidden");
        assert_eq!(json["error"]["exit_code"], 42);
        assert_eq!(json["error"]["reason"], "HOST_NOT_ALLOWED");
        assert!(json["error"]["message"].is_string());
        assert!(json["error"].get("holder_pid").is_none());

        let plain = serde_json::to_value(ApiError::unauthorised().document()).unwrap();
        assert_eq!(plain["error"]["code"], "unauthorised");
        assert!(plain["error"].get("reason").is_none());
        assert!(plain["error"].get("holder").is_none());
    }

    /// D-F12-62, D-F12-70: a conflict names what holds the machine, and a refusal of the class a
    /// command has keeps that command's number.
    #[test]
    fn a_conflict_is_47_and_names_its_holder() {
        let busy = ApiError::refused(Reason::OperationInProgress)
            .with_holder("op_01JD3W5N8Q0000000000000002");
        let json = serde_json::to_value(busy.document()).unwrap();
        assert_eq!(json["error"]["code"], "conflict");
        assert_eq!(json["error"]["exit_code"], 47);
        assert_eq!(json["error"]["reason"], "OPERATION_IN_PROGRESS");
        assert_eq!(json["error"]["holder"], "op_01JD3W5N8Q0000000000000002");
        assert_eq!(busy.status(), 409);
        let approval = ApiError::of(ErrorClass::ApprovalNeeded, "the list changed")
            .with_reason(Some("ACTIONS_CHANGED"));
        assert_eq!(approval.status(), 409);
        assert_eq!(approval.class().number(), 16);
    }

    #[test]
    fn a_failure_inside_a_resource_keeps_the_commands_class() {
        let not_synced = ApiError::from(KbError::NotSynced);
        assert_eq!(not_synced.class(), ErrorClass::KbNotSynced);
        assert_eq!(not_synced.status(), 409);
        assert_eq!(not_synced.message(), KbError::NotSynced.to_string());

        let locked = ApiError::from(StateError::Locked {
            pid: Some(7),
            holder: None,
        });
        assert_eq!(locked.class(), ErrorClass::StateLocked);
        assert_eq!(locked.holder_pid(), Some(7));

        let through_kb = ApiError::from(KbError::State(StateError::NotInitialised {
            root: "root".into(),
        }));
        assert_eq!(through_kb.class(), ErrorClass::StateNotInitialised);
    }

    #[test]
    fn a_channel_this_build_trusts_no_key_for_is_unavailable_and_never_the_callers_mistake() {
        for channel in ["beta", "stable"] {
            let error = KbError::NoTrustedKeys {
                channel: channel.to_owned(),
            };
            let sentence = error.to_string();
            let mapped = ApiError::from(error);
            assert_eq!(mapped.class(), ErrorClass::KbUnavailable);
            assert_eq!(mapped.class().number(), 22);
            assert_eq!(mapped.reason(), Some("NO_TRUSTED_KEYS"));
            // Not a client error: nothing the caller sent is wrong.
            assert_eq!(mapped.status(), 503);
            assert_eq!(mapped.message(), sentence);
            assert!(mapped.message().contains(channel));
            let document = serde_json::to_value(mapped.document()).unwrap();
            assert_eq!(document["error"]["code"], "kb_unavailable");
            assert_eq!(document["error"]["reason"], "NO_TRUSTED_KEYS");
        }
    }

    /// The model endpoint answers with this plane's document and two more members (spec F11,
    /// D-F11-21). So an answer written there must read here, member for member: one error
    /// document on both planes, not two that look alike.
    #[test]
    fn the_error_document_here_parses_as_f12s() {
        use fire_types::{EndpointErrorBody, EndpointErrorDocument, ErrorType, RefusalReason};

        let there = EndpointErrorDocument {
            error: EndpointErrorBody {
                code: ErrorClass::NotFound.name().to_owned(),
                exit_code: ErrorClass::NotFound.number(),
                message: "No model of that name is configured.".to_owned(),
                reason: Some(RefusalReason::ModelNotConfigured),
                kind: ErrorType::NotFoundError,
                param: Some("model".to_owned()),
            },
        };
        let written = serde_json::to_string(&there).unwrap();
        let here: ErrorDocument = serde_json::from_str(&written).unwrap();
        assert_eq!(here.error.code, there.error.code);
        assert_eq!(here.error.exit_code, there.error.exit_code);
        assert_eq!(here.error.message, there.error.message);
        assert_eq!(here.error.reason.as_deref(), Some("MODEL_NOT_CONFIGURED"));
        assert_eq!(here.error.holder_pid, None);

        // And the other way: every member this plane writes is one that document names, with
        // the two it adds stated — so a client of either plane reads `error.code` the same.
        let ours = serde_json::to_value(ApiError::not_found().document()).unwrap();
        let mut theirs = serde_json::to_value(&there).unwrap();
        let body = theirs["error"].as_object_mut().unwrap();
        assert!(body.remove("type").is_some());
        assert!(body.remove("param").is_some());
        for member in ours["error"].as_object().unwrap().keys() {
            assert!(
                body.contains_key(member),
                "`{member}` is not in the endpoint's document"
            );
        }
    }
}
