// SPDX-License-Identifier: Apache-2.0
//! A check for a new release of Fire, and what applies to the one it finds (spec F17, D-F17-36
//! … D-F17-38).

use fire_state::{StateDir, StateLock};
use fire_types::{
    ArtifactKind, AvailableRelease, Channel, CheckRecord, InstallMethod, ReleaseManifest,
    ReleasePointer, ReleaseTrust, Timestamp, UpdateApplies, UpdateFailure, UpdateMode,
};

use crate::error::{Class, Reason, Result, UpdateError};
use crate::keys::Keyring;
use crate::records;
use crate::release::{self, Standing, SystemFacts, Trusting, Verified};
use crate::source::ReleaseSource;
use crate::version::Version;

/// The release running now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    /// Its version, as `fire --version` prints it.
    pub version: String,
    /// Its sequence, from the install manifest.
    pub sequence: Option<u64>,
    /// The channel the install manifest names.
    pub channel: Option<Channel>,
    /// The target this program was built for.
    pub target: String,
    /// The state root's layout.
    pub layout: u32,
}

/// What a check is asked.
#[derive(Debug, Clone, Copy)]
pub struct CheckRequest<'a> {
    /// The channel followed.
    pub channel: Channel,
    /// The keys, and whether an unsigned release is accepted (`--unsigned`, with `--from`).
    pub trusting: Trusting<'a>,
    /// The release running now.
    pub running: &'a Running,
    /// This system's facts, for `minimum_os`.
    pub facts: &'a SystemFacts,
    /// Who applies a new release.
    pub mode: UpdateMode,
    /// How the install was made.
    pub method: InstallMethod,
    /// Whether this process may replace the install's programs.
    pub updatable: bool,
}

/// What a check found.
// One is made per check and handed back at once: boxing the large member buys nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// The release running is the newest.
    UpToDate,
    /// The channel's newest release is not newer than the running one (a channel switched to
    /// one that is behind, D-F17-43).
    NotNewer {
        /// Its version.
        version: String,
    },
    /// A newer release, verified.
    Available {
        /// The pointer that named it, when there was one.
        pointer: Option<ReleasePointer>,
        /// Its document.
        release: Box<Verified<ReleaseManifest>>,
        /// What applies to it, as `available.json` now says.
        available: AvailableRelease,
    },
}

/// Checks `source` for the newest release of the channel, records the result under `update/`
/// and raises the floor when a verified document passed rows 1 to 4. The lock is the caller's:
/// the server's, or a one-shot command's.
pub fn check(
    source: &dyn ReleaseSource,
    dir: &StateDir,
    lock: &StateLock,
    request: &CheckRequest<'_>,
) -> Result<Found> {
    let mut pointer_sha256 = None;
    let result = check_inner(source, dir, lock, request, &mut pointer_sha256);
    let error = match &result {
        Err(UpdateError::Refused { reason, message }) => Some(UpdateFailure {
            reason: reason.as_str().to_owned(),
            message: message.clone(),
            at: Timestamp::now(),
        }),
        _ => None,
    };
    records::set_last_check(
        dir,
        lock,
        &CheckRecord {
            schema_version: fire_types::SCHEMA_VERSION,
            at: Timestamp::now(),
            pointer_sha256,
            error,
        },
    )?;
    result
}

fn check_inner(
    source: &dyn ReleaseSource,
    dir: &StateDir,
    lock: &StateLock,
    request: &CheckRequest<'_>,
    pointer_sha256: &mut Option<String>,
) -> Result<Found> {
    let channel = request.channel;
    let floor = records::floors(dir)?.floor(channel);
    let running = request.running;

    let pointer = match source.pointer(channel)? {
        Some(bytes) => {
            let sha = release::sha256_hex(&bytes);
            // A document refused for this very pointer is not fetched again (D-F17-37).
            if let Some(last) = records::last_check(dir)?
                && last.pointer_sha256.as_deref() == Some(sha.as_str())
                && let Some(failure) = &last.error
                && let Some(reason) = reason_named(&failure.reason)
                && reason.class() == Class::Integrity
            {
                *pointer_sha256 = Some(sha);
                return Err(UpdateError::refused(reason, failure.message.clone()));
            }
            *pointer_sha256 = Some(sha);
            let pointer = release::read_pointer(&bytes, channel)?;
            if pointer.sequence < floor {
                return Err(UpdateError::refused(
                    Reason::ReleaseRollback,
                    format!(
                        "the `{}` pointer names release {}, older than release {floor} that this \
                         machine has verified",
                        channel.as_str(),
                        pointer.sequence
                    ),
                ));
            }
            if running.sequence == Some(pointer.sequence) {
                records::set_available(dir, lock, None)?;
                return Ok(Found::UpToDate);
            }
            Some(pointer)
        }
        None => None,
    };

    let tag = pointer.as_ref().map_or("", |pointer| pointer.tag.as_str());
    let bytes = source.fetch(tag, "release.json", release::DOCUMENT_MAX_BYTES)?;
    let verified = release::read_release(&bytes, pointer.as_ref(), channel, request.trusting)?;
    let document = &verified.document;
    let standing = release::against_floor(document, floor, running.sequence)?;
    // Rows 1 to 4 passed: a verified document raises the floor, applied or not. Development
    // and unsigned acceptances never do (D-F17-26).
    if verified.trust == ReleaseTrust::Verified {
        records::raise_floor(dir, lock, channel, document.sequence)?;
    }
    if standing == Standing::UpToDate {
        records::set_available(dir, lock, None)?;
        return Ok(Found::UpToDate);
    }
    if release::against_running(document, &running.version, false).is_err() {
        records::set_available(dir, lock, None)?;
        return Ok(Found::NotNewer {
            version: document.version.clone(),
        });
    }

    let refused_here =
        records::refused(&records::history(dir)?).contains(&(channel, document.sequence));
    let (applies, reason) = decide(document, request, refused_here);
    let available = AvailableRelease {
        schema_version: fire_types::SCHEMA_VERSION,
        channel,
        sequence: document.sequence,
        version: document.version.clone(),
        layout_version: document.layout(),
        trust: verified.trust,
        checked_at: Timestamp::now(),
        applies,
        reason: reason.map(|reason| reason.as_str().to_owned()),
    };
    records::set_available(dir, lock, Some(&available))?;
    Ok(Found::Available {
        pointer,
        release: Box::new(verified),
        available,
    })
}

/// What applies to a newer release here (D-F17-38), and why when it is not `ask` or `auto`.
pub fn decide(
    release: &ReleaseManifest,
    request: &CheckRequest<'_>,
    refused_here: bool,
) -> (UpdateApplies, Option<Reason>) {
    if let Err(error) = release::minimum_os(release, request.facts) {
        return (UpdateApplies::Refused, error.reason());
    }
    if let Err(error) = release::files_for(release, &request.running.target, &[ArtifactKind::Cli]) {
        return (UpdateApplies::Refused, error.reason());
    }
    let self_updating = matches!(
        request.method,
        InstallMethod::Script | InstallMethod::Desktop
    );
    if !self_updating {
        return (UpdateApplies::Notice, Some(Reason::InstallNotUpdatable));
    }
    if !request.updatable {
        return (UpdateApplies::Notice, Some(Reason::InstallNotWritable));
    }
    if request.mode != UpdateMode::AutoPatch || refused_here {
        return (UpdateApplies::Ask, None);
    }
    let same_minor = match (
        Version::parse(&release.version),
        Version::parse(&request.running.version),
    ) {
        (Some(offered), Some(running)) => {
            offered.major() == running.major() && offered.minor() == running.minor()
        }
        _ => false,
    };
    let same_channel = request
        .running
        .channel
        .is_none_or(|channel| channel == release.channel);
    if same_minor && same_channel && release.layout() <= request.running.layout {
        (UpdateApplies::Auto, None)
    } else {
        (UpdateApplies::Ask, None)
    }
}

/// The reason a recorded code names.
fn reason_named(code: &str) -> Option<Reason> {
    const INTEGRITY: [Reason; 9] = [
        Reason::ReleaseChannelMismatch,
        Reason::ReleasePointerMismatch,
        Reason::ReleaseSchemaUnknown,
        Reason::ReleaseUnsigned,
        Reason::ReleaseKeyUntrusted,
        Reason::ReleaseSignatureInvalid,
        Reason::ReleaseRollback,
        Reason::ReleaseDowngrade,
        Reason::BundlesMismatch,
    ];
    INTEGRITY.into_iter().find(|reason| reason.as_str() == code)
}

/// The keys and trust a check uses: the compiled-in keys, or a folder's with `--update-keys`.
pub fn keyring(update_keys: Option<&std::path::Path>) -> Result<Keyring> {
    match update_keys {
        Some(dir) => Keyring::from_dir(dir),
        None => Ok(Keyring::compiled_in()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::KeyRole;
    use crate::release::tests::{TARGET, key, pointer_of, release, sign_release};
    use crate::source::FolderSource;

    struct Root {
        _tmp: tempfile::TempDir,
        dir: StateDir,
        lock: StateLock,
    }

    fn root() -> Root {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state");
        std::fs::create_dir_all(&path).unwrap();
        let lock = StateLock::acquire(&path, "test", "0").unwrap();
        Root {
            dir: StateDir::new(&path),
            lock,
            _tmp: tmp,
        }
    }

    fn running(version: &str, sequence: u64) -> Running {
        Running {
            version: version.to_owned(),
            sequence: Some(sequence),
            channel: Some(Channel::Edge),
            target: TARGET.to_owned(),
            layout: 1,
        }
    }

    fn folder_with(doc: &ReleaseManifest, with_pointer: bool) -> (tempfile::TempDir, FolderSource) {
        let tmp = tempfile::tempdir().unwrap();
        let bytes = serde_json::to_vec_pretty(doc).unwrap();
        std::fs::write(tmp.path().join("release.json"), &bytes).unwrap();
        if with_pointer {
            let pointer = pointer_of(doc, &bytes);
            std::fs::write(
                tmp.path().join("latest.json"),
                serde_json::to_vec(&pointer).unwrap(),
            )
            .unwrap();
        }
        let source = FolderSource::new(tmp.path());
        (tmp, source)
    }

    fn request<'a>(
        keys: &'a Keyring,
        running: &'a Running,
        facts: &'a SystemFacts,
        mode: UpdateMode,
    ) -> CheckRequest<'a> {
        CheckRequest {
            channel: Channel::Edge,
            trusting: Trusting {
                keys,
                allow_unsigned: false,
            },
            running,
            facts,
            mode,
            method: InstallMethod::Script,
            updatable: true,
        }
    }

    #[test]
    fn a_verified_release_raises_the_floor_and_an_older_one_is_then_a_rollback() {
        let root = root();
        let keys = Keyring::of(vec![key(1, KeyRole::Dev)], false);
        let facts = SystemFacts::default();
        let now = running("0.7.0-edge.10", 10);

        let mut newer = release(Channel::Edge, 12, "0.7.0-edge.12");
        sign_release(&mut newer, 1);
        let (_a, source) = folder_with(&newer, true);
        let found = check(
            &source,
            &root.dir,
            &root.lock,
            &request(&keys, &now, &facts, UpdateMode::Ask),
        )
        .unwrap();
        let Found::Available { available, .. } = found else {
            panic!("{found:?}")
        };
        assert_eq!(available.applies, UpdateApplies::Ask);
        assert_eq!(records::floors(&root.dir).unwrap().floor(Channel::Edge), 12);
        assert_eq!(records::available(&root.dir).unwrap(), Some(available));

        // In `ask` mode the release whose verification raised the floor to its own sequence is
        // still offered: equal to the floor passes (A-F17-18).
        let again = check(
            &source,
            &root.dir,
            &root.lock,
            &request(&keys, &now, &facts, UpdateMode::Ask),
        )
        .unwrap();
        assert!(matches!(again, Found::Available { .. }), "{again:?}");

        let mut older = release(Channel::Edge, 11, "0.7.0-edge.11");
        sign_release(&mut older, 1);
        let (_b, source) = folder_with(&older, true);
        let error = check(
            &source,
            &root.dir,
            &root.lock,
            &request(&keys, &now, &facts, UpdateMode::Ask),
        )
        .unwrap_err();
        assert_eq!(error.reason(), Some(Reason::ReleaseRollback));
        let last = records::last_check(&root.dir).unwrap().unwrap();
        assert_eq!(last.error.unwrap().reason, "RELEASE_ROLLBACK");
    }

    #[test]
    fn development_and_unsigned_acceptances_never_raise_the_floor() {
        let root = root();
        let facts = SystemFacts::default();
        let now = running("0.7.0-edge.10", 10);
        let mut signed = release(Channel::Edge, 12, "0.7.0-edge.12");
        sign_release(&mut signed, 1);
        let (_a, source) = folder_with(&signed, false);
        let development = Keyring::of(vec![key(1, KeyRole::Dev)], true);
        let found = check(
            &source,
            &root.dir,
            &root.lock,
            &request(&development, &now, &facts, UpdateMode::Ask),
        )
        .unwrap();
        let Found::Available { available, .. } = found else {
            panic!()
        };
        assert_eq!(available.trust, ReleaseTrust::Development);
        assert_eq!(records::floors(&root.dir).unwrap().floor(Channel::Edge), 0);

        let unsigned = release(Channel::Edge, 13, "0.7.0-edge.13");
        let (_b, source) = folder_with(&unsigned, false);
        let none = Keyring::default();
        let mut asked = request(&none, &now, &facts, UpdateMode::Ask);
        asked.trusting.allow_unsigned = true;
        let found = check(&source, &root.dir, &root.lock, &asked).unwrap();
        let Found::Available { available, .. } = found else {
            panic!()
        };
        assert_eq!(available.trust, ReleaseTrust::Unsigned);
        assert_eq!(records::floors(&root.dir).unwrap().floor(Channel::Edge), 0);
    }

    #[test]
    fn the_running_release_is_up_to_date_and_an_older_version_is_not_newer() {
        let root = root();
        let keys = Keyring::of(vec![key(1, KeyRole::Dev)], false);
        let facts = SystemFacts::default();
        let mut doc = release(Channel::Edge, 10, "0.7.0-edge.10");
        sign_release(&mut doc, 1);
        let (_a, source) = folder_with(&doc, true);
        let now = running("0.7.0-edge.10", 10);
        assert_eq!(
            check(
                &source,
                &root.dir,
                &root.lock,
                &request(&keys, &now, &facts, UpdateMode::Ask)
            )
            .unwrap(),
            Found::UpToDate
        );
        let ahead = running("0.8.0", 20);
        let mut beta_running = ahead.clone();
        beta_running.sequence = Some(20);
        let found = check(
            &source,
            &root.dir,
            &root.lock,
            &request(&keys, &beta_running, &facts, UpdateMode::Ask),
        );
        // Sequence 10 is below no floor here, so it is read, and it is not newer than 0.8.0.
        assert_eq!(
            found.unwrap(),
            Found::NotNewer {
                version: "0.7.0-edge.10".to_owned()
            }
        );
    }

    #[test]
    fn auto_patch_applies_a_same_minor_release_and_asks_for_the_rest() {
        let keys = Keyring::default();
        let facts = SystemFacts::default();
        let now = running("0.7.0-edge.10", 10);
        let asked = request(&keys, &now, &facts, UpdateMode::AutoPatch);
        let same = release(Channel::Edge, 12, "0.7.0-edge.12");
        assert_eq!(decide(&same, &asked, false).0, UpdateApplies::Auto);
        // A refused sequence, a new minor, a raised layout, a channel switch: ask.
        assert_eq!(decide(&same, &asked, true).0, UpdateApplies::Ask);
        let minor = release(Channel::Edge, 12, "0.8.0-edge.12");
        assert_eq!(decide(&minor, &asked, false).0, UpdateApplies::Ask);
        let mut layout = same.clone();
        layout.layout_version = Some(2);
        assert_eq!(decide(&layout, &asked, false).0, UpdateApplies::Ask);
        let mut switched = now.clone();
        switched.channel = Some(Channel::Beta);
        let asked_switched = request(&keys, &switched, &facts, UpdateMode::AutoPatch);
        assert_eq!(decide(&same, &asked_switched, false).0, UpdateApplies::Ask);
        // `ask` asks.
        assert_eq!(
            decide(&same, &request(&keys, &now, &facts, UpdateMode::Ask), false).0,
            UpdateApplies::Ask
        );
        // A package, or a folder the person cannot write: a notice.
        let mut package = asked;
        package.method = InstallMethod::Package;
        assert_eq!(
            decide(&same, &package, false),
            (UpdateApplies::Notice, Some(Reason::InstallNotUpdatable))
        );
        let mut locked = asked;
        locked.updatable = false;
        assert_eq!(
            decide(&same, &locked, false),
            (UpdateApplies::Notice, Some(Reason::InstallNotWritable))
        );
    }

    #[test]
    fn a_document_refused_for_a_pointer_is_not_fetched_again_until_the_pointer_changes() {
        let root = root();
        let keys = Keyring::default();
        let facts = SystemFacts::default();
        let now = running("0.7.0-edge.10", 10);
        let doc = release(Channel::Edge, 12, "0.7.0-edge.12");
        let (tmp, source) = folder_with(&doc, true);
        let asked = request(&keys, &now, &facts, UpdateMode::Ask);
        assert_eq!(
            check(&source, &root.dir, &root.lock, &asked)
                .unwrap_err()
                .reason(),
            Some(Reason::ReleaseUnsigned)
        );
        // The document goes; the same pointer gives the same refusal without reading it.
        std::fs::remove_file(tmp.path().join("release.json")).unwrap();
        assert_eq!(
            check(&source, &root.dir, &root.lock, &asked)
                .unwrap_err()
                .reason(),
            Some(Reason::ReleaseUnsigned)
        );
    }
}
