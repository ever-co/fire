// SPDX-License-Identifier: Apache-2.0
//! Why an update, an install or the service refused or failed (spec F17, D-F17-48).
//!
//! Every refusal carries one reason code, written as the spec names it, and the reason decides
//! the exit class. The command line turns the class into its number; this crate names none.

use fire_state::StateError;

/// A reason code of spec F17 §9.6.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reason {
    /// The pointer is not this product's, or not of the channel asked for (D-F17-37, row 1).
    ReleaseChannelMismatch,
    /// `release.json` is not the document the pointer names (row 2).
    ReleasePointerMismatch,
    /// A document is too large, does not parse, or has a schema version this build cannot read.
    ReleaseSchemaUnknown,
    /// No signature at all (row 3).
    ReleaseUnsigned,
    /// Signatures, none of them by a key trusted for the document's channel (row 3).
    ReleaseKeyUntrusted,
    /// A signature by a trusted key that does not verify (row 3).
    ReleaseSignatureInvalid,
    /// The sequence is below the channel's floor (row 4).
    ReleaseRollback,
    /// The version is not above the running one, and no downgrade was asked for (row 5).
    ReleaseDowngrade,
    /// The machine is older than the release's minimum (row 6).
    MinimumOs,
    /// The release has no programs for this target (row 7).
    NoReleaseForTarget,
    /// `bundles.json` is not the release's (row 8).
    BundlesMismatch,
    /// A file is larger than listed (row 9).
    SizeMismatch,
    /// A file's digest is not the one listed (row 9).
    DigestMismatch,
    /// The staged program failed its preflight (D-F17-39).
    PreflightFailed,
    /// Nothing answered.
    Offline,
    /// The release host did not answer in time.
    Timeout,
    /// The release host answered with an error status.
    HttpStatus,
    /// The connection could not be secured.
    ConnectionNotSecured,
    /// This build has no network transport.
    TransportUnavailable,
    /// The channel has no release.
    NoReleaseOnChannel,
    /// This install's method allows no self-update (D-F17-29).
    InstallNotUpdatable,
    /// The install's folder cannot be written with the person's rights.
    InstallNotWritable,
    /// Updates are applied by a controller (`managed`).
    UpdatesManaged,
    /// The programs could not be replaced; what was done was put back.
    SwapFailed,
    /// A rollback failed: the previous release does not serve either.
    RollbackFailed,
    /// The update failed its health check and was rolled back (D-F17-41).
    UpdateRolledBack,
    /// The account has no service manager to register with.
    ServiceManagerUnavailable,
    /// The service manager refused the registration.
    ServiceRegisterFailed,
    /// The service did not start, or its server did not answer within 60 seconds.
    ServiceStartFailed,
    /// The service did not stop in time.
    ServiceStopTimeout,
    /// The service is not registered.
    ServiceNotRegistered,
    /// A system-scope service is built in M8 (D-F17-35).
    SystemServiceNotBuilt,
    /// The program running is not the one the release lists for this target (D-F17-31).
    ProgramNotInRelease,
    /// The release raises the state root's layout and that was not asked for (D-F17-42).
    LayoutNotAllowed,
}

/// The class of a reason, which decides the exit code and the HTTP status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Class {
    /// 25 `release_integrity`.
    Integrity,
    /// 26 `release_unavailable`.
    Unavailable,
    /// 23 `artifact_integrity`.
    Artifact,
    /// 7 `unsupported_platform`.
    Platform,
    /// 17 `elevation_needed`: a folder the person cannot write; no elevation is attempted.
    NotWritable,
    /// 47 `conflict`.
    Conflict,
    /// 48 `service_failed`.
    Service,
    /// 18 `update_rolled_back`.
    RolledBack,
    /// 1 `failed`.
    Failed,
}

impl Reason {
    /// The code, as the spec writes it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReleaseChannelMismatch => "RELEASE_CHANNEL_MISMATCH",
            Self::ReleasePointerMismatch => "RELEASE_POINTER_MISMATCH",
            Self::ReleaseSchemaUnknown => "RELEASE_SCHEMA_UNKNOWN",
            Self::ReleaseUnsigned => "RELEASE_UNSIGNED",
            Self::ReleaseKeyUntrusted => "RELEASE_KEY_UNTRUSTED",
            Self::ReleaseSignatureInvalid => "RELEASE_SIGNATURE_INVALID",
            Self::ReleaseRollback => "RELEASE_ROLLBACK",
            Self::ReleaseDowngrade => "RELEASE_DOWNGRADE",
            Self::MinimumOs => "MINIMUM_OS",
            Self::NoReleaseForTarget => "NO_RELEASE_FOR_TARGET",
            Self::BundlesMismatch => "BUNDLES_MISMATCH",
            Self::SizeMismatch => "SIZE_MISMATCH",
            Self::DigestMismatch => "DIGEST_MISMATCH",
            Self::PreflightFailed => "PREFLIGHT_FAILED",
            Self::Offline => "OFFLINE",
            Self::Timeout => "TIMEOUT",
            Self::HttpStatus => "HTTP_STATUS",
            Self::ConnectionNotSecured => "CONNECTION_NOT_SECURED",
            Self::TransportUnavailable => "TRANSPORT_UNAVAILABLE",
            Self::NoReleaseOnChannel => "NO_RELEASE_ON_CHANNEL",
            Self::InstallNotUpdatable => "INSTALL_NOT_UPDATABLE",
            Self::InstallNotWritable => "INSTALL_NOT_WRITABLE",
            Self::UpdatesManaged => "UPDATES_MANAGED",
            Self::SwapFailed => "SWAP_FAILED",
            Self::RollbackFailed => "ROLLBACK_FAILED",
            Self::UpdateRolledBack => "UPDATE_ROLLED_BACK",
            Self::ServiceManagerUnavailable => "SERVICE_MANAGER_UNAVAILABLE",
            Self::ServiceRegisterFailed => "SERVICE_REGISTER_FAILED",
            Self::ServiceStartFailed => "SERVICE_START_FAILED",
            Self::ServiceStopTimeout => "SERVICE_STOP_TIMEOUT",
            Self::ServiceNotRegistered => "SERVICE_NOT_REGISTERED",
            Self::SystemServiceNotBuilt => "SYSTEM_SERVICE_NOT_BUILT",
            Self::ProgramNotInRelease => "PROGRAM_NOT_IN_RELEASE",
            Self::LayoutNotAllowed => "LAYOUT_NOT_ALLOWED",
        }
    }

    /// Its class (D-F17-48).
    pub const fn class(self) -> Class {
        match self {
            Self::ReleaseChannelMismatch
            | Self::ReleasePointerMismatch
            | Self::ReleaseSchemaUnknown
            | Self::ReleaseUnsigned
            | Self::ReleaseKeyUntrusted
            | Self::ReleaseSignatureInvalid
            | Self::ReleaseRollback
            | Self::ReleaseDowngrade
            | Self::BundlesMismatch
            | Self::PreflightFailed
            | Self::ProgramNotInRelease => Class::Integrity,
            Self::Offline
            | Self::Timeout
            | Self::HttpStatus
            | Self::ConnectionNotSecured
            | Self::TransportUnavailable
            | Self::NoReleaseOnChannel
            | Self::NoReleaseForTarget => Class::Unavailable,
            Self::SizeMismatch | Self::DigestMismatch => Class::Artifact,
            Self::MinimumOs | Self::InstallNotUpdatable | Self::SystemServiceNotBuilt => {
                Class::Platform
            }
            Self::InstallNotWritable => Class::NotWritable,
            Self::UpdatesManaged | Self::LayoutNotAllowed => Class::Conflict,
            Self::ServiceManagerUnavailable
            | Self::ServiceRegisterFailed
            | Self::ServiceStartFailed
            | Self::ServiceStopTimeout
            | Self::ServiceNotRegistered => Class::Service,
            Self::UpdateRolledBack => Class::RolledBack,
            Self::SwapFailed | Self::RollbackFailed => Class::Failed,
        }
    }
}

/// Why an update, an install or the service did not do what was asked.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    /// Refused or failed, with a reason code.
    #[error("{message}")]
    Refused {
        /// The reason code.
        reason: Reason,
        /// A sentence for a person.
        message: String,
    },
    /// The state root could not be read or written.
    #[error(transparent)]
    State(#[from] StateError),
}

impl UpdateError {
    /// A refusal with its reason.
    pub fn refused(reason: Reason, message: impl Into<String>) -> Self {
        Self::Refused {
            reason,
            message: message.into(),
        }
    }

    /// The reason, when it is a refusal.
    pub const fn reason(&self) -> Option<Reason> {
        match self {
            Self::Refused { reason, .. } => Some(*reason),
            Self::State(_) => None,
        }
    }
}

/// The result type of this crate.
pub type Result<T> = std::result::Result<T, UpdateError>;

/// The reason a failed fetch gives.
pub(crate) fn net_reason(error: &fire_net::NetError) -> Reason {
    use fire_net::NetError;
    match error {
        NetError::Timeout { .. } => Reason::Timeout,
        NetError::Unreachable { .. } => Reason::Offline,
        NetError::Tls { .. } => Reason::ConnectionNotSecured,
        NetError::TooLarge { .. } => Reason::SizeMismatch,
        NetError::Status { .. } | NetError::NotHttps(_) => Reason::HttpStatus,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_names_its_class_as_the_spec_does() {
        assert_eq!(Reason::ReleaseRollback.class(), Class::Integrity);
        assert_eq!(Reason::PreflightFailed.class(), Class::Integrity);
        assert_eq!(Reason::NoReleaseForTarget.class(), Class::Unavailable);
        assert_eq!(Reason::DigestMismatch.class(), Class::Artifact);
        assert_eq!(Reason::MinimumOs.class(), Class::Platform);
        assert_eq!(Reason::InstallNotWritable.class(), Class::NotWritable);
        assert_eq!(Reason::UpdatesManaged.class(), Class::Conflict);
        assert_eq!(Reason::ServiceStartFailed.class(), Class::Service);
        assert_eq!(Reason::UpdateRolledBack.class(), Class::RolledBack);
        assert_eq!(Reason::RollbackFailed.class(), Class::Failed);
        assert_eq!(
            Reason::ReleaseSignatureInvalid.as_str(),
            "RELEASE_SIGNATURE_INVALID"
        );
    }
}
