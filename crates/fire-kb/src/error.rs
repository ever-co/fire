// SPDX-License-Identifier: Apache-2.0
//! Why the knowledge-base client refused something (spec F03, D-F03-10).
//!
//! Every way a release can be rejected has a name, a stable code and a test. The codes are the
//! knowledge-base tools' own codes, so one failure has one name in both repositories, and a
//! script or a controller can branch on `fire kb sync --json`'s `error.reason`.
//!
//! There is no "could not check, continue" variant anywhere in this enumeration. That is the
//! point of it.

use std::fmt;
use std::path::PathBuf;

use fire_state::StateError;

/// The result type of this crate.
pub type Result<T> = std::result::Result<T, KbError>;

/// What went wrong.
#[derive(Debug, thiserror::Error)]
pub enum KbError {
    /// A release was refused. The reason says which check failed.
    #[error("the knowledge-base release was refused — {0}")]
    Rejected(#[from] RejectReason),
    /// The state root could not be read or written.
    #[error(transparent)]
    State(#[from] StateError),
    /// No release has ever been accepted, so there is nothing to answer with.
    #[error("no knowledge base has been synced yet: run `fire kb sync`")]
    NotSynced,
    /// The source could not be reached, or there is no transport to reach it with.
    #[error("the knowledge base could not be fetched: {reason}")]
    Unavailable {
        /// What stopped the fetch.
        reason: String,
    },
    /// This build holds no key it trusts for the channel, so it can verify no release on it.
    ///
    /// Not a mistake on the command line: nothing the user typed is wrong, and nothing they can
    /// type will fix it. The knowledge base is unavailable to this build on this channel, so it is
    /// reported as unavailable, with a reason a script or a view can tell from a network failure.
    #[error(
        "this build of Fire trusts no key for the `{channel}` channel, so no release on it can be \
         verified"
    )]
    NoTrustedKeys {
        /// The channel that was asked for.
        channel: String,
    },
    /// The command line asked for something that cannot be done.
    #[error("{0}")]
    Usage(String),
    /// The release's tier of model candidates cannot be used here: it has none, has one this
    /// Fire cannot read, or it is not on this machine (spec F03, D-F03-56 … D-F03-58). The code
    /// says which.
    #[error("{reason}")]
    Tier {
        /// `CANDIDATES_NONE`, `CANDIDATES_UNREADABLE` or `CANDIDATES_NOT_FETCHED`.
        code: &'static str,
        /// Why, in a sentence.
        reason: String,
    },
    /// A file under `kb/` could not be read or written.
    #[error("cannot {action} {}: {source}", .path.display())]
    Io {
        /// What was being done.
        action: &'static str,
        /// The file or folder.
        path: PathBuf,
        /// The system's error.
        #[source]
        source: std::io::Error,
    },
}

impl KbError {
    /// Wraps a system error with what was being done and to which path.
    pub fn io(action: &'static str, path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            action,
            path: path.into(),
            source,
        }
    }

    /// The sentence for a person, on a build of Fire for `channel`.
    ///
    /// It is the error's own sentence, with one exception. "Run `fire kb sync`" is advice a
    /// build cannot follow on a channel it trusts no key for: the sync would answer
    /// `NO_TRUSTED_KEYS`. So when nothing is synced on such a build the sentence says that, and
    /// stops; it names no other command, because the first draft of it did and the command it
    /// named does not work on such a build either (D-F03-43).
    ///
    /// The command line and the local API both take the sentence from here, so that a refusal
    /// reads the same in a terminal and in a view.
    pub fn sentence_on(&self, channel: fire_types::Channel) -> String {
        self.sentence_with(channel, &crate::TrustedKeys::compiled_in(channel))
    }

    /// [`Self::sentence_on`], over the keys the build holds for `channel`.
    fn sentence_with(&self, channel: fire_types::Channel, keys: &crate::TrustedKeys) -> String {
        if matches!(self, Self::NotSynced) && keys.is_empty() {
            format!(
                "no knowledge base has been synced yet, and this build of Fire trusts no key for \
                 the `{}` channel it was built for, so `fire kb sync` cannot fetch one until a \
                 release is signed for that channel",
                channel.as_str()
            )
        } else {
            self.to_string()
        }
    }

    /// The reject reason's code, when this is a refusal.
    pub fn reason_code(&self) -> Option<&'static str> {
        match self {
            Self::Rejected(reason) => Some(reason.code()),
            Self::NoTrustedKeys { .. } => Some("NO_TRUSTED_KEYS"),
            Self::Tier { code, .. } => Some(code),
            _ => None,
        }
    }
}

/// Why a release was refused, in the order the checks run (spec F03, §3.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RejectReason {
    /// `manifest.json` could not be read.
    ManifestUnreadable(String),
    /// `manifest.json` is not the shape of a manifest.
    ManifestInvalid(String),
    /// The release's schema is not a major this Fire reads.
    UnsupportedSchema {
        /// What the manifest says.
        found: String,
        /// What this Fire reads.
        supported: Vec<String>,
    },
    /// The release is for another channel.
    ChannelMismatch {
        /// The channel that was asked for.
        expected: String,
        /// The channel the manifest names.
        found: String,
    },
    /// The manifest records a signature policy that is not this channel's.
    PolicyMismatch {
        /// What the manifest records.
        found: String,
        /// What Fire's own table says.
        expected: String,
    },
    /// There is no signature file beside the manifest.
    SignatureMissing,
    /// The signature file is not a minisign file.
    SignatureMalformed(String),
    /// No block was signed by a key this Fire trusts.
    UnknownKey(String),
    /// A block does not verify against the key it names.
    BadSignature(String),
    /// A block's trusted comment does not name this release.
    TrustedCommentMismatch(String),
    /// A key trusted in one role signed as another.
    RoleMismatch(String),
    /// The verified roles do not satisfy the channel's policy.
    PolicyNotMet {
        /// The channel.
        channel: String,
        /// The roles that did verify.
        have: Vec<String>,
        /// What the channel needs.
        needs: String,
    },
    /// The release has expired.
    Expired {
        /// When it expired.
        expires: String,
        /// Now.
        now: String,
    },
    /// The release claims to have been made more than a day in the future.
    NotYetValid {
        /// When it claims to have been made.
        created: String,
        /// Now.
        now: String,
    },
    /// The release number is below the channel's anti-rollback floor.
    Rollback {
        /// The release offered.
        release: u64,
        /// The last release accepted on this channel.
        floor: u64,
    },
    /// The release needs a newer Fire.
    FireTooOld {
        /// What the manifest needs.
        needs: String,
        /// What this build is.
        running: String,
    },
    /// The archive named in the manifest is not there.
    BundleMissing(String),
    /// The archive's size or hash is not the one the manifest signed.
    BundleMismatch(String),
    /// An entry's path could leave the release directory.
    UnsafePath(String),
    /// An entry is not a regular file.
    UnsafeEntry(String),
    /// Two entries have the same path.
    DuplicateEntry(String),
    /// Something is over one of the limits.
    TooLarge(String),
    /// The archive does not decode.
    ArchiveCorrupt(String),
    /// A file the manifest lists is not in the archive.
    FileMissing(String),
    /// A file's size or hash is not the one the manifest signed.
    FileMismatch(String),
    /// The archive carries a file the manifest does not list.
    UnlistedFile(String),
    /// `artifacts_index` does not match the listed `index/artifacts.json`.
    ArtifactsIndexMismatch,
    /// One of the fourteen indices is not in the release.
    IndexMissing(String),
    /// An index does not parse against its type.
    IndexInvalid {
        /// Which file.
        file: String,
        /// What is wrong with it.
        detail: String,
    },
    /// `latest.json` names a manifest hash that the fetched manifest does not have.
    LatestMismatch {
        /// What the pointer says.
        expected: String,
        /// What the manifest hashes to.
        found: String,
    },
    /// `latest.json` could not be read.
    LatestInvalid(String),
    /// The directory given to `--kb-source` is a knowledge-base checkout, not a compiled bundle.
    SourceNotCompiled(String),
    /// There is no transport built to fetch a release with (spec F03, D-F03-14).
    TransportUnavailable(String),
    /// An archive of the release's model candidates is not the one the manifest signed: its
    /// size, its hash, or what it unpacks to (spec F03, D-F03-57).
    CandidatesMismatch(String),
}

impl RejectReason {
    /// The stable code. It is the same string the knowledge base's own tools print.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ManifestUnreadable(_) => "MANIFEST_UNREADABLE",
            Self::ManifestInvalid(_) => "MANIFEST_INVALID",
            Self::UnsupportedSchema { .. } => "UNSUPPORTED_SCHEMA",
            Self::ChannelMismatch { .. } => "CHANNEL_MISMATCH",
            Self::PolicyMismatch { .. } => "POLICY_MISMATCH",
            Self::SignatureMissing => "SIGNATURE_MISSING",
            Self::SignatureMalformed(_) => "SIGNATURE_MALFORMED",
            Self::UnknownKey(_) => "UNKNOWN_KEY",
            Self::BadSignature(_) => "BAD_SIGNATURE",
            Self::TrustedCommentMismatch(_) => "TRUSTED_COMMENT_MISMATCH",
            Self::RoleMismatch(_) => "ROLE_MISMATCH",
            Self::PolicyNotMet { .. } => "SIGNATURE_POLICY_NOT_MET",
            Self::Expired { .. } => "EXPIRED",
            Self::NotYetValid { .. } => "NOT_YET_VALID",
            Self::Rollback { .. } => "ROLLBACK",
            Self::FireTooOld { .. } => "FIRE_TOO_OLD",
            Self::BundleMissing(_) => "BUNDLE_MISSING",
            Self::BundleMismatch(_) => "BUNDLE_HASH_MISMATCH",
            Self::UnsafePath(_) => "UNSAFE_PATH",
            Self::UnsafeEntry(_) => "UNSAFE_ENTRY",
            Self::DuplicateEntry(_) => "DUPLICATE_ENTRY",
            Self::TooLarge(_) => "TOO_LARGE",
            Self::ArchiveCorrupt(_) => "ARCHIVE_CORRUPT",
            Self::FileMissing(_) => "FILE_MISSING",
            Self::FileMismatch(_) => "FILE_HASH_MISMATCH",
            Self::UnlistedFile(_) => "UNLISTED_FILE",
            Self::ArtifactsIndexMismatch => "ARTIFACTS_INDEX_MISMATCH",
            Self::IndexMissing(_) => "INDEX_MISSING",
            Self::IndexInvalid { .. } => "INDEX_INVALID",
            Self::LatestMismatch { .. } => "LATEST_MISMATCH",
            Self::LatestInvalid(_) => "LATEST_INVALID",
            Self::SourceNotCompiled(_) => "SOURCE_NOT_COMPILED",
            Self::TransportUnavailable(_) => "TRANSPORT_UNAVAILABLE",
            Self::CandidatesMismatch(_) => "CANDIDATES_MISMATCH",
        }
    }
}

impl std::error::Error for RejectReason {}

impl fmt::Display for RejectReason {
    #[allow(clippy::too_many_lines)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let detail = match self {
            Self::ManifestUnreadable(detail)
            | Self::ManifestInvalid(detail)
            | Self::SignatureMalformed(detail)
            | Self::RoleMismatch(detail)
            | Self::BundleMismatch(detail)
            | Self::LatestInvalid(detail)
            | Self::SourceNotCompiled(detail)
            | Self::TransportUnavailable(detail)
            | Self::CandidatesMismatch(detail) => detail.clone(),
            Self::UnsupportedSchema { found, supported } => format!(
                "the release says `{found}`; this Fire reads {}",
                supported.join(", ")
            ),
            Self::ChannelMismatch { expected, found } => {
                format!("asked for channel `{expected}`, the manifest says `{found}`")
            }
            Self::PolicyMismatch { found, expected } => format!(
                "the manifest records the signature policy `{found}`, which is not this channel's (`{expected}`)"
            ),
            Self::SignatureMissing => "there is no signature beside the manifest".to_owned(),
            Self::UnknownKey(ids) => format!("no trusted key for signature key id(s) {ids}"),
            Self::BadSignature(id) => format!("the signature by key {id} does not verify"),
            Self::TrustedCommentMismatch(comment) => {
                format!("a trusted comment does not name this release: {comment}")
            }
            Self::PolicyNotMet {
                channel,
                have,
                needs,
            } => {
                let have = if have.is_empty() {
                    "none".to_owned()
                } else {
                    have.join(", ")
                };
                format!("channel `{channel}` needs {needs}; verified roles: {have}")
            }
            Self::Expired { expires, now } => format!("it expired at {expires} (now {now})"),
            Self::NotYetValid { created, now } => {
                format!("it says it was made at {created}, which is after now ({now})")
            }
            Self::Rollback { release, floor } => format!(
                "release {release} is older than the last one accepted on this channel ({floor})"
            ),
            Self::FireTooOld { needs, running } => {
                format!("it needs Fire {needs} or newer, and this is {running}")
            }
            Self::BundleMissing(name) => format!("the archive {name} is not there"),
            Self::UnsafePath(path) => format!("an entry's path could leave the release: {path}"),
            Self::UnsafeEntry(path) => format!("{path} is not a regular file"),
            Self::DuplicateEntry(path) => format!("{path} appears twice"),
            Self::TooLarge(what) => format!("{what} is over a limit"),
            Self::ArchiveCorrupt(detail) => format!("the archive does not decode: {detail}"),
            Self::FileMissing(path) => format!("{path} is listed but missing"),
            Self::FileMismatch(path) => format!("{path} does not match its size or hash"),
            Self::UnlistedFile(path) => format!("{path} is not listed in the manifest"),
            Self::ArtifactsIndexMismatch => {
                "artifacts_index does not match the listed index/artifacts.json".to_owned()
            }
            Self::IndexMissing(file) => format!("{file} is not in the release"),
            Self::IndexInvalid { file, detail } => format!("{file}: {detail}"),
            Self::LatestMismatch { expected, found } => format!(
                "latest.json says the manifest hashes to {expected}, and it hashes to {found}"
            ),
        };
        write!(f, "{}: {detail}", self.code())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn one_of_each() -> Vec<RejectReason> {
        let text = || "x".to_owned();
        vec![
            RejectReason::ManifestUnreadable(text()),
            RejectReason::ManifestInvalid(text()),
            RejectReason::UnsupportedSchema {
                found: text(),
                supported: vec![text()],
            },
            RejectReason::ChannelMismatch {
                expected: text(),
                found: text(),
            },
            RejectReason::PolicyMismatch {
                found: text(),
                expected: text(),
            },
            RejectReason::SignatureMissing,
            RejectReason::SignatureMalformed(text()),
            RejectReason::UnknownKey(text()),
            RejectReason::BadSignature(text()),
            RejectReason::TrustedCommentMismatch(text()),
            RejectReason::RoleMismatch(text()),
            RejectReason::PolicyNotMet {
                channel: text(),
                have: Vec::new(),
                needs: text(),
            },
            RejectReason::Expired {
                expires: text(),
                now: text(),
            },
            RejectReason::NotYetValid {
                created: text(),
                now: text(),
            },
            RejectReason::Rollback {
                release: 1,
                floor: 2,
            },
            RejectReason::FireTooOld {
                needs: text(),
                running: text(),
            },
            RejectReason::BundleMissing(text()),
            RejectReason::BundleMismatch(text()),
            RejectReason::UnsafePath(text()),
            RejectReason::UnsafeEntry(text()),
            RejectReason::DuplicateEntry(text()),
            RejectReason::TooLarge(text()),
            RejectReason::ArchiveCorrupt(text()),
            RejectReason::FileMissing(text()),
            RejectReason::FileMismatch(text()),
            RejectReason::UnlistedFile(text()),
            RejectReason::ArtifactsIndexMismatch,
            RejectReason::IndexMissing(text()),
            RejectReason::IndexInvalid {
                file: text(),
                detail: text(),
            },
            RejectReason::LatestMismatch {
                expected: text(),
                found: text(),
            },
            RejectReason::LatestInvalid(text()),
            RejectReason::SourceNotCompiled(text()),
            RejectReason::TransportUnavailable(text()),
            RejectReason::CandidatesMismatch(text()),
        ]
    }

    #[test]
    fn every_reason_has_its_own_code_and_says_it() {
        let reasons = one_of_each();
        let codes: BTreeSet<&str> = reasons.iter().map(RejectReason::code).collect();
        assert_eq!(codes.len(), reasons.len(), "two reasons share a code");
        for reason in &reasons {
            let shown = reason.to_string();
            assert!(shown.starts_with(reason.code()), "{shown}");
            assert!(shown.len() > reason.code().len() + 2, "{shown}");
        }
    }

    #[test]
    fn a_refusal_carries_its_code_through_the_error_type() {
        let error = KbError::from(RejectReason::Rollback {
            release: 3,
            floor: 7,
        });
        assert_eq!(error.reason_code(), Some("ROLLBACK"));
        assert!(error.to_string().contains("release 3 is older"));
        assert_eq!(KbError::NotSynced.reason_code(), None);
    }

    /// Spec F03, D-F03-43: the advice to sync is given where a sync can work, and nowhere else.
    /// Every channel of this build has its keys, so the build without them is made here.
    #[test]
    fn nothing_synced_advises_a_sync_only_on_a_build_that_holds_a_key() {
        use fire_types::Channel;
        let advice = "run `fire kb sync`";
        for channel in [Channel::Edge, Channel::Beta, Channel::Stable] {
            let with_keys = KbError::NotSynced.sentence_on(channel);
            assert!(with_keys.contains(advice), "{with_keys}");

            let without = KbError::NotSynced.sentence_with(channel, &crate::TrustedKeys::none());
            assert!(!without.contains(advice), "{without}");
            assert!(without.contains("trusts no key"), "{without}");
            assert!(without.contains(channel.as_str()), "{without}");

            // Any other failure says the same on both.
            let usage = KbError::Usage("no".to_owned());
            let said = usage.sentence_with(channel, &crate::TrustedKeys::none());
            assert_eq!(said, usage.sentence_on(channel));
        }
    }
}
