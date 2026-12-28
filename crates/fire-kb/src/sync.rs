// SPDX-License-Identifier: Apache-2.0
//! Syncing a channel, and the posture that comes out of it (spec F03, D-F03-20).
//!
//! `sync` is the one function the command line and the local API call. It asks a source which
//! release is newest, fetches it, verifies it against the trust boundary, and — only then —
//! writes it. Nothing reaches the state root before every check of §3.6 has passed.
//!
//! Past expiry Fire **keeps serving** the release it has, warns, and refuses to start a new step
//! of safety class `S3` or `S4` until a sync succeeds. A stale knowledge base may never break a
//! machine that is already set up (Q-F03-7).

use fire_state::StateLock;
use fire_types::kb::{CurrentRelease, SignerRole, TrustLevel};
use fire_types::{Channel, SafetyClass};

use crate::archive::Limits;
use crate::error::{KbError, Result};
use crate::keys::TrustedKeys;
use crate::source::{BundleSource, FetchedContent};
use crate::store::KbStore;
use crate::verify::{Content, Request, Verified};

/// What Fire is working with right now.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum KbPosture {
    /// A release is in use and has not expired.
    Fresh,
    /// A release is in use and has not expired, but the last sync attempt failed.
    Stale,
    /// The release in use has expired and no newer one could be verified.
    Expired,
    /// Nothing has ever been accepted.
    None,
}

impl KbPosture {
    /// The posture as it is written in `fire kb status --json`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::Stale => "stale",
            Self::Expired => "expired",
            Self::None => "none",
        }
    }

    /// Whether a new step of this safety class may be started.
    ///
    /// Only an expired knowledge base holds anything back, and only system-level work: a running
    /// plan is not stopped and a working configuration is not changed (Q-F03-7).
    pub const fn allows(self, safety: SafetyClass) -> bool {
        match self {
            Self::Fresh | Self::Stale => true,
            Self::Expired => matches!(safety, SafetyClass::S0 | SafetyClass::S1 | SafetyClass::S2),
            Self::None => false,
        }
    }

    /// Whether any knowledge is available at all.
    pub const fn has_knowledge(self) -> bool {
        !matches!(self, Self::None)
    }

    /// The posture of a release at `now`, given whether the last sync attempt failed.
    pub fn of(current: Option<&CurrentRelease>, now: i64, last_sync_failed: bool) -> Self {
        match current {
            None => Self::None,
            Some(release) if release.is_expired(now) => Self::Expired,
            Some(_) if last_sync_failed => Self::Stale,
            Some(_) => Self::Fresh,
        }
    }
}

/// What to do on a sync.
pub struct SyncOptions<'a> {
    /// The channel to sync.
    pub channel: Channel,
    /// The knowledge base's schema major.
    pub major: u32,
    /// Now, in seconds since the Unix epoch.
    pub now: i64,
    /// This build of Fire's version.
    pub fire_version: &'a str,
    /// The keys the release must verify against.
    pub keys: &'a TrustedKeys,
    /// What the archive reader accepts.
    pub limits: Limits,
}

impl<'a> SyncOptions<'a> {
    /// The usual options: the compiled-in keys for the channel, the default limits, the clock.
    pub fn new(channel: Channel, now: i64, keys: &'a TrustedKeys) -> Self {
        Self {
            channel,
            major: 1,
            now,
            fire_version: crate::FIRE_VERSION,
            keys,
            limits: Limits::default(),
        }
    }
}

/// What a sync did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOutcome {
    /// The release now in use.
    pub current: CurrentRelease,
    /// Whether anything changed. `false` when the source offered the release already in use.
    pub changed: bool,
    /// The release that was in use before, when there was one.
    pub previous: Option<u64>,
    /// The releases whose folders were removed.
    pub pruned: Vec<u64>,
    /// Which roles signed the release.
    pub roles: Vec<SignerRole>,
    /// How it was trusted.
    pub trust: TrustLevel,
    /// Where it came from.
    pub source: String,
}

/// Fetches, verifies and installs the newest release a source offers (spec F03, §3.6).
pub fn sync(
    store: &KbStore,
    lock: &StateLock,
    source: &dyn BundleSource,
    options: &SyncOptions<'_>,
) -> Result<SyncOutcome> {
    if options.keys.is_empty() {
        return Err(KbError::NoTrustedKeys {
            channel: options.channel.as_str().to_owned(),
        });
    }
    let previous = store.current()?;
    let release = source
        .latest(options.channel, options.major)?
        .ok_or_else(|| KbError::Unavailable {
            reason: format!(
                "{} offers no release on the `{}` channel for schema major {}",
                source.describe(),
                options.channel.as_str(),
                options.major
            ),
        })?;

    let fetched = source.fetch(options.channel, options.major, release)?;
    let floor = store.floor(options.channel)?;
    let verified = verify_fetched(&fetched, floor, options)?;

    // A release this Fire cannot read is refused here, before it is written (spec F03,
    // D-F03-54). Its indices are parsed from the verified bytes exactly as `Kb::open` parses
    // them from the disk. Written first and read afterwards, such a release became the one in
    // use and raised the floor: nothing could be opened after it, and nothing synced past it.
    crate::release::Release::load(
        verified.manifest.clone(),
        verified.manifest_sha256.clone(),
        &verified.files,
    )?;

    let already = previous.as_ref().is_some_and(|current| {
        current.release == verified.manifest.release
            && current.channel == verified.manifest.channel
            && current.manifest_sha256 == verified.manifest_sha256
    });

    // The release in use, offered again and trusted as it was, is left where it is: installing it
    // would remove the folder that is being read — by `fire serve`, among others — and on Windows a
    // folder another process has a file open in cannot be renamed into its place (spec F12,
    // D-F12-88).
    if already
        && let Some(current) = previous
            .clone()
            .filter(|current| current.trust == verified.trust)
    {
        return Ok(SyncOutcome {
            changed: false,
            previous: Some(current.release),
            pruned: Vec::new(),
            roles: verified.roles.clone(),
            trust: verified.trust,
            source: source.describe(),
            current,
        });
    }

    let (current, pruned) = store.install(lock, &verified)?;
    Ok(SyncOutcome {
        changed: !already,
        previous: previous.map(|release| release.release),
        pruned,
        roles: verified.roles.clone(),
        trust: verified.trust,
        source: source.describe(),
        current,
    })
}

/// Verifies bytes a source handed over, whichever shape they came in.
fn verify_fetched(
    fetched: &crate::source::FetchedRelease,
    floor: Option<u64>,
    options: &SyncOptions<'_>,
) -> Result<Verified> {
    let content = match &fetched.content {
        FetchedContent::Archive(bytes) => Content::Archive(bytes),
        FetchedContent::Files(files) => Content::Files(files.clone()),
    };
    Ok(crate::verify(Request {
        manifest_bytes: &fetched.manifest_bytes,
        signature_text: fetched.signature_text.as_deref(),
        keys: options.keys,
        channel: options.channel,
        now: options.now,
        floor,
        fire_version: options.fire_version,
        content,
        limits: options.limits,
    })?)
}

/// Re-verifies the release on disk, without fetching anything (`fire kb verify`).
pub fn verify_stored(store: &KbStore, options: &SyncOptions<'_>) -> Result<Verified> {
    let current = store.current()?.ok_or(KbError::NotSynced)?;
    let manifest_bytes = store.read_manifest(current.release)?;
    let signature_text = store.read_signature(current.release)?;
    let files = store.read_release(current.release)?;
    Ok(crate::verify(Request {
        manifest_bytes: &manifest_bytes,
        signature_text: signature_text.as_deref(),
        keys: options.keys,
        channel: current.channel,
        now: options.now,
        // The release on disk was accepted at or above the floor already; re-verifying it must
        // not fail because the floor has since risen past it (that is what a sync is for).
        floor: None,
        fire_version: options.fire_version,
        content: Content::Files(files),
        limits: options.limits,
    })?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(expires: i64) -> CurrentRelease {
        CurrentRelease {
            schema_version: fire_types::SCHEMA_VERSION,
            channel: Channel::Edge,
            major: 1,
            release: 7,
            manifest_sha256: "a".repeat(64),
            created: "2026-11-12T09:00:00Z"
                .parse()
                .unwrap_or_else(|e| panic!("{e}")),
            expires: fire_types::kb::KbTimestamp::from_unix_seconds(expires)
                .unwrap_or_else(|| panic!("a timestamp")),
            trust: TrustLevel::BuiltIn,
            roles: vec![SignerRole::Dev],
            keys_next: Vec::new(),
            source_repo: "ever-co/fire-kb".to_owned(),
            source_commit: "0".repeat(40),
            accepted: fire_types::Timestamp::now(),
        }
    }

    /// A source nobody may ask.
    struct NeverAsked;

    impl BundleSource for NeverAsked {
        fn describe(&self) -> String {
            panic!("the source was asked to describe itself");
        }

        fn latest(&self, _: Channel, _: u32) -> Result<Option<u64>> {
            panic!("the source was asked for its newest release");
        }

        fn fetch(&self, _: Channel, _: u32, _: u64) -> Result<crate::source::FetchedRelease> {
            panic!("the source was asked for a release");
        }
    }

    /// Spec F03, D-F03-43. Every channel of this build has its keys, so the empty set is given.
    #[test]
    fn a_channel_with_no_trusted_key_is_refused_before_its_source_is_asked() {
        let root = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap_or_else(|e| panic!("{e}"));
        let store = KbStore::new(root.path());
        let keys = TrustedKeys::none();
        for channel in [Channel::Edge, Channel::Beta, Channel::Stable] {
            let options = SyncOptions::new(channel, 1_794_560_400, &keys);
            let error = sync(&store, &lock, &NeverAsked, &options).unwrap_err();
            assert_eq!(error.reason_code(), Some("NO_TRUSTED_KEYS"));
            assert!(error.to_string().contains(channel.as_str()), "{error}");
        }
    }

    #[test]
    fn the_four_postures_are_reached() {
        let now = 1_794_560_400;
        assert_eq!(KbPosture::of(None, now, false), KbPosture::None);
        assert_eq!(
            KbPosture::of(Some(&release(now + 86_400)), now, false),
            KbPosture::Fresh
        );
        assert_eq!(
            KbPosture::of(Some(&release(now + 86_400)), now, true),
            KbPosture::Stale
        );
        assert_eq!(
            KbPosture::of(Some(&release(now - 1)), now, false),
            KbPosture::Expired
        );
        assert_eq!(
            KbPosture::of(Some(&release(now - 1)), now, true),
            KbPosture::Expired,
            "expired wins over stale"
        );
    }

    #[test]
    fn only_an_expired_knowledge_base_holds_system_level_work_back() {
        for posture in [KbPosture::Fresh, KbPosture::Stale] {
            for safety in [
                SafetyClass::S0,
                SafetyClass::S1,
                SafetyClass::S2,
                SafetyClass::S3,
                SafetyClass::S4,
            ] {
                assert!(posture.allows(safety), "{posture:?} {safety:?}");
            }
            assert!(posture.has_knowledge());
        }
        assert!(KbPosture::Expired.allows(SafetyClass::S2));
        assert!(!KbPosture::Expired.allows(SafetyClass::S3));
        assert!(!KbPosture::Expired.allows(SafetyClass::S4));
        assert!(KbPosture::Expired.has_knowledge());

        assert!(!KbPosture::None.allows(SafetyClass::S0));
        assert!(!KbPosture::None.has_knowledge());
        assert_eq!(KbPosture::Expired.as_str(), "expired");
    }
}
