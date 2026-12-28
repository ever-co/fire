// SPDX-License-Identifier: Apache-2.0
//! What a release must pass, in order (spec F17, D-F17-37): the pointer, the release document,
//! its signature, the floor, the version, the system, the target, the bundles document.
//! Row 9, each file while it downloads, is [`crate::stage`]'s.

use fire_types::release::{PRODUCT, signed_bytes};
use fire_types::{
    ArtifactKind, BundlesManifest, Channel, ReleaseArtifact, ReleaseManifest, ReleasePointer,
    ReleaseTrust, SCHEMA_VERSION,
};
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use crate::error::{Reason, Result, UpdateError};
use crate::keys::Keyring;
use crate::version::Version;

/// The most a pointer may be (row 1).
pub const POINTER_MAX_BYTES: u64 = 64 * 1024;
/// The most a signed document may be (row 2).
pub const DOCUMENT_MAX_BYTES: u64 = 1024 * 1024;

/// A signed document that passed its checks, with its digest and its trust.
#[derive(Debug, Clone, PartialEq)]
pub struct Verified<T> {
    /// The document.
    pub document: T,
    /// The SHA-256 of its bytes as fetched.
    pub sha256: String,
    /// How it was trusted.
    pub trust: ReleaseTrust,
}

/// How to hold a document to its signatures.
#[derive(Debug, Clone, Copy)]
pub struct Trusting<'a> {
    /// The keys.
    pub keys: &'a Keyring,
    /// `--unsigned`: a document with no valid signature is accepted as `unsigned`.
    pub allow_unsigned: bool,
}

/// Row 1: the pointer is at most 64 KiB, this product's, and of the channel asked for.
pub fn read_pointer(bytes: &[u8], channel: Channel) -> Result<ReleasePointer> {
    let pointer: ReleasePointer = parse(bytes, POINTER_MAX_BYTES, "latest.json")?;
    if pointer.product != PRODUCT || pointer.channel != channel {
        return Err(UpdateError::refused(
            Reason::ReleaseChannelMismatch,
            format!(
                "latest.json is the pointer of {} on `{}`, not of {PRODUCT} on `{}`",
                pointer.product,
                pointer.channel.as_str(),
                channel.as_str()
            ),
        ));
    }
    Ok(pointer)
}

/// Rows 2 and 3: `release.json` is at most 1 MiB, the document the pointer names (when there is
/// one), a schema this build reads, of the channel, and signed by a key trusted for it.
pub fn read_release(
    bytes: &[u8],
    pointer: Option<&ReleasePointer>,
    channel: Channel,
    trusting: Trusting<'_>,
) -> Result<Verified<ReleaseManifest>> {
    let sha256 = sha256_hex(bytes);
    if let Some(pointer) = pointer
        && pointer.release_sha256 != sha256
    {
        return Err(UpdateError::refused(
            Reason::ReleasePointerMismatch,
            format!(
                "release.json of {} is not the document latest.json names",
                pointer.tag
            ),
        ));
    }
    let release: ReleaseManifest = parse(bytes, DOCUMENT_MAX_BYTES, "release.json")?;
    if release.product != PRODUCT || release.channel != channel {
        return Err(UpdateError::refused(
            Reason::ReleaseChannelMismatch,
            format!(
                "release.json is a release of {} on `{}`, not of {PRODUCT} on `{}`",
                release.product,
                release.channel.as_str(),
                channel.as_str()
            ),
        ));
    }
    if let Some(pointer) = pointer
        && (pointer.sequence != release.sequence || pointer.version != release.version)
    {
        return Err(UpdateError::refused(
            Reason::ReleasePointerMismatch,
            "latest.json and release.json name different releases",
        ));
    }
    let trust = crate::verify::signatures(
        release.signed,
        &release.signatures,
        &payload(&release)?,
        channel,
        trusting.keys,
        trusting.allow_unsigned,
    )?;
    Ok(Verified {
        document: release,
        sha256,
        trust,
    })
}

/// Row 8: `bundles.json` passes rows 2 to 4 on its own and names the release's `release.json`.
pub fn read_bundles(
    bytes: &[u8],
    pointer: Option<&ReleasePointer>,
    release: &Verified<ReleaseManifest>,
    trusting: Trusting<'_>,
) -> Result<Verified<BundlesManifest>> {
    let sha256 = sha256_hex(bytes);
    let mismatch = |why: &str| UpdateError::refused(Reason::BundlesMismatch, why.to_owned());
    if pointer.is_some_and(|pointer| pointer.bundles_sha256 != sha256) {
        return Err(mismatch(
            "bundles.json is not the document latest.json names",
        ));
    }
    let bundles: BundlesManifest = parse(bytes, DOCUMENT_MAX_BYTES, "bundles.json")?;
    let release_doc = &release.document;
    if bundles.product != PRODUCT
        || bundles.channel != release_doc.channel
        || bundles.sequence != release_doc.sequence
        || bundles.version != release_doc.version
        || bundles.release_sha256 != release.sha256
    {
        return Err(mismatch(
            "bundles.json does not describe this release: its packages carry another release.json",
        ));
    }
    let trust = crate::verify::signatures(
        bundles.signed,
        &bundles.signatures,
        &payload(&bundles)?,
        release_doc.channel,
        trusting.keys,
        trusting.allow_unsigned,
    )?;
    Ok(Verified {
        document: bundles,
        sha256,
        trust,
    })
}

/// The payload a document is signed over, the bytes of its `*.payload.json` (D-F17-22).
pub fn payload<T: serde::Serialize>(document: &T) -> Result<Vec<u8>> {
    signed_bytes(document).map_err(|error| {
        UpdateError::refused(
            Reason::ReleaseSchemaUnknown,
            format!("the document cannot be written in its canonical form: {error}"),
        )
    })
}

/// Where a release stands against the floor and the running release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// It is the release running now.
    UpToDate,
    /// It is another release, at or above the floor.
    Other,
}

/// Row 4: the sequence is not below the channel's floor; equal to the running release's is "up to
/// date".
pub fn against_floor(
    release: &ReleaseManifest,
    floor: u64,
    running_sequence: Option<u64>,
) -> Result<Standing> {
    if release.sequence < floor {
        return Err(UpdateError::refused(
            Reason::ReleaseRollback,
            format!(
                "release {} is older than release {floor}, which this machine has already verified \
                 on `{}`: an older signed release is never installed again",
                release.sequence,
                release.channel.as_str()
            ),
        ));
    }
    Ok(if running_sequence == Some(release.sequence) {
        Standing::UpToDate
    } else {
        Standing::Other
    })
}

/// Row 5: the version is above the running one, unless a downgrade was asked for.
pub fn against_running(release: &ReleaseManifest, running: &str, downgrade: bool) -> Result<()> {
    let newer = match (Version::parse(&release.version), Version::parse(running)) {
        (Some(offered), Some(running)) => offered > running,
        // A version this build cannot read is not newer than anything.
        _ => false,
    };
    if newer || downgrade {
        return Ok(());
    }
    Err(UpdateError::refused(
        Reason::ReleaseDowngrade,
        format!(
            "{} is not newer than {running}; `fire update --downgrade` installs it",
            release.version
        ),
    ))
}

/// The facts of this system a release's `minimum_os` is held to. An unknown fact passes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemFacts {
    /// `windows`, `linux` or `macos`.
    pub os: String,
    /// The Windows build, `10.0.19045`.
    pub windows: Option<String>,
    /// The macOS version, `14.5`.
    pub macos: Option<String>,
    /// The glibc version; `None` also when the C library is not glibc and it is not known.
    pub glibc: Option<String>,
}

/// Row 6: the system is not older than the release's minimum.
pub fn minimum_os(release: &ReleaseManifest, facts: &SystemFacts) -> Result<()> {
    let (have, need) = match facts.os.as_str() {
        "windows" => (facts.windows.as_deref(), &release.minimum_os.windows),
        "macos" => (facts.macos.as_deref(), &release.minimum_os.macos),
        "linux" => (facts.glibc.as_deref(), &release.minimum_os.linux_glibc),
        _ => (None, &release.minimum_os.windows),
    };
    let Some(have) = have else {
        return Ok(());
    };
    if dotted(have) >= dotted(need) {
        return Ok(());
    }
    Err(UpdateError::refused(
        Reason::MinimumOs,
        format!(
            "release {} needs {} {need} or newer; this machine has {have}",
            release.version,
            match facts.os.as_str() {
                "linux" => "glibc",
                "macos" => "macOS",
                _ => "Windows",
            }
        ),
    ))
}

/// Row 7: the programs of `kinds` this target needs, each listed for it. `cli` is required;
/// the other kinds are taken when the release lists them.
pub fn files_for(
    release: &ReleaseManifest,
    target: &str,
    kinds: &[ArtifactKind],
) -> Result<Vec<ReleaseArtifact>> {
    let files: Vec<ReleaseArtifact> = release
        .artifacts
        .iter()
        .filter(|artifact| artifact.target == target && kinds.contains(&artifact.kind))
        .cloned()
        .collect();
    if !files.iter().any(|file| file.kind == ArtifactKind::Cli) {
        return Err(UpdateError::refused(
            Reason::NoReleaseForTarget,
            format!("release {} has no `fire` for {target}", release.version),
        ));
    }
    Ok(files)
}

/// Lower-case hexadecimal SHA-256.
pub fn sha256_hex(bytes: &[u8]) -> String {
    crate::hex(&Sha256::digest(bytes))
}

/// A dotted version as numbers, for `minimum_os`: `10.0.19045` → `[10, 0, 19045]`.
fn dotted(text: &str) -> Vec<u64> {
    text.split('.')
        .map(|part| {
            part.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        })
        .collect()
}

/// A document of at most `max` bytes in a schema version this build reads.
fn parse<T: DeserializeOwned>(bytes: &[u8], max: u64, name: &str) -> Result<T> {
    let unknown = |why: String| UpdateError::refused(Reason::ReleaseSchemaUnknown, why);
    if bytes.len() as u64 > max {
        return Err(unknown(format!(
            "{name} is larger than the {max} bytes allowed"
        )));
    }
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| unknown(format!("{name} is not JSON: {error}")))?;
    if value
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        .is_some_and(|found| found > u64::from(SCHEMA_VERSION))
    {
        return Err(unknown(format!(
            "{name} is written in a newer schema than this build reads; update Fire by hand"
        )));
    }
    serde_json::from_value(value).map_err(|error| {
        unknown(format!(
            "{name} is not a document this build reads: {error}"
        ))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::keys::{KeyRole, TrustedKey, key_id};
    use fire_types::release::release_tag;
    use fire_types::{BundleArtifact, BundleFormat, BundleKind, MinimumOs, Timestamp};

    pub(crate) const TARGET: &str = "x86_64-unknown-linux-gnu";

    pub(crate) fn release(channel: Channel, sequence: u64, version: &str) -> ReleaseManifest {
        ReleaseManifest {
            schema_version: 1,
            product: PRODUCT.to_owned(),
            version: version.to_owned(),
            channel,
            sequence,
            commit: "0".repeat(40),
            built_at: Timestamp::now(),
            signed: false,
            minimum_os: MinimumOs::default(),
            layout_version: None,
            artifacts: vec![ReleaseArtifact {
                kind: ArtifactKind::Cli,
                target: TARGET.to_owned(),
                os: "linux".to_owned(),
                arch: "x86_64".to_owned(),
                file: format!("fire-{TARGET}"),
                bytes: 3,
                sha256: sha256_hex(b"abc"),
            }],
            signatures: Vec::new(),
        }
    }

    pub(crate) fn sign_release(release: &mut ReleaseManifest, seed: u8) {
        release.signed = true;
        release.signatures.clear();
        let payload = payload(release).unwrap();
        release
            .signatures
            .push(crate::verify::sign(&payload, &[seed; 32]));
    }

    pub(crate) fn key(seed: u8, role: KeyRole) -> TrustedKey {
        let public = ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
            .verifying_key()
            .to_bytes();
        TrustedKey {
            role,
            name: format!("{seed}.pub"),
            key_id: key_id(&public),
            public,
        }
    }

    pub(crate) fn pointer_of(release: &ReleaseManifest, bytes: &[u8]) -> ReleasePointer {
        ReleasePointer {
            schema_version: 1,
            product: PRODUCT.to_owned(),
            channel: release.channel,
            sequence: release.sequence,
            version: release.version.clone(),
            tag: release_tag(release.channel, release.sequence),
            release_sha256: sha256_hex(bytes),
            bundles_sha256: String::new(),
        }
    }

    fn reason<T: std::fmt::Debug>(result: Result<T>) -> Reason {
        result.unwrap_err().reason().unwrap()
    }

    fn keys() -> Keyring {
        Keyring::of(vec![key(1, KeyRole::Dev), key(2, KeyRole::Release)], false)
    }

    fn trusting(keys: &Keyring) -> Trusting<'_> {
        Trusting {
            keys,
            allow_unsigned: false,
        }
    }

    #[test]
    fn row_1_the_pointer_of_another_channel_or_product_or_too_large_is_refused() {
        let doc = release(Channel::Edge, 10, "0.7.0-edge.10");
        let pointer = pointer_of(&doc, b"{}");
        let bytes = serde_json::to_vec(&pointer).unwrap();
        assert_eq!(read_pointer(&bytes, Channel::Edge).unwrap(), pointer);
        assert_eq!(
            reason(read_pointer(&bytes, Channel::Beta)),
            Reason::ReleaseChannelMismatch
        );
        let mut other = pointer.clone();
        other.product = "something-else".to_owned();
        assert_eq!(
            reason(read_pointer(
                &serde_json::to_vec(&other).unwrap(),
                Channel::Edge
            )),
            Reason::ReleaseChannelMismatch
        );
        let big = vec![b' '; 70 * 1024];
        assert_eq!(
            reason(read_pointer(&big, Channel::Edge)),
            Reason::ReleaseSchemaUnknown
        );
    }

    #[test]
    fn rows_2_and_3_the_document_the_pointer_names_signed_by_a_trusted_key() {
        let keys = keys();
        let mut doc = release(Channel::Edge, 10, "0.7.0-edge.10");
        sign_release(&mut doc, 1);
        let bytes = serde_json::to_vec_pretty(&doc).unwrap();
        let pointer = pointer_of(&doc, &bytes);
        let verified =
            read_release(&bytes, Some(&pointer), Channel::Edge, trusting(&keys)).unwrap();
        assert_eq!(verified.trust, ReleaseTrust::Verified);
        assert_eq!(verified.sha256, pointer.release_sha256);

        // Another document than the one named.
        let mut changed = bytes.clone();
        changed.push(b'\n');
        assert_eq!(
            reason(read_release(
                &changed,
                Some(&pointer),
                Channel::Edge,
                trusting(&keys)
            )),
            Reason::ReleasePointerMismatch
        );
        // A newer schema.
        let mut newer = serde_json::to_value(&doc).unwrap();
        newer["schema_version"] = 2.into();
        assert_eq!(
            reason(read_release(
                &serde_json::to_vec(&newer).unwrap(),
                None,
                Channel::Edge,
                trusting(&keys)
            )),
            Reason::ReleaseSchemaUnknown
        );
        // One byte changed in what was signed: the signature fails.
        let mut forged = doc.clone();
        forged.artifacts[0].sha256 = "f".repeat(64);
        assert_eq!(
            reason(read_release(
                &serde_json::to_vec(&forged).unwrap(),
                None,
                Channel::Edge,
                trusting(&keys)
            )),
            Reason::ReleaseSignatureInvalid
        );
        // The dev key does not count on `beta`.
        let mut beta = release(Channel::Beta, 10, "0.7.0-beta.10");
        sign_release(&mut beta, 1);
        assert_eq!(
            reason(read_release(
                &serde_json::to_vec(&beta).unwrap(),
                None,
                Channel::Beta,
                trusting(&keys)
            )),
            Reason::ReleaseKeyUntrusted
        );
        // Unsigned.
        let unsigned = release(Channel::Stable, 10, "0.7.0");
        assert_eq!(
            reason(read_release(
                &serde_json::to_vec(&unsigned).unwrap(),
                None,
                Channel::Stable,
                trusting(&keys)
            )),
            Reason::ReleaseUnsigned
        );
    }

    #[test]
    fn row_4_below_the_floor_is_a_rollback_and_the_running_sequence_is_up_to_date() {
        let doc = release(Channel::Edge, 10, "0.7.0-edge.10");
        assert_eq!(against_floor(&doc, 10, None).unwrap(), Standing::Other);
        assert_eq!(
            against_floor(&doc, 9, Some(10)).unwrap(),
            Standing::UpToDate
        );
        assert_eq!(
            reason(against_floor(&doc, 11, None)),
            Reason::ReleaseRollback
        );
    }

    #[test]
    fn row_5_only_a_newer_version_unless_a_downgrade_is_asked_for() {
        let doc = release(Channel::Edge, 10, "0.7.0-edge.10");
        assert!(against_running(&doc, "0.7.0-edge.9", false).is_ok());
        assert!(against_running(&doc, "0.1.0-dev", false).is_ok());
        assert_eq!(
            reason(against_running(&doc, "0.7.0-edge.10", false)),
            Reason::ReleaseDowngrade
        );
        assert_eq!(
            reason(against_running(&doc, "0.7.0", false)),
            Reason::ReleaseDowngrade
        );
        assert!(against_running(&doc, "0.7.0", true).is_ok());
    }

    #[test]
    fn row_6_an_older_system_is_refused_and_an_unknown_one_passes() {
        let doc = release(Channel::Edge, 10, "0.7.0-edge.10");
        let facts = |os: &str, value: Option<&str>| SystemFacts {
            os: os.to_owned(),
            windows: value.map(str::to_owned),
            macos: value.map(str::to_owned),
            glibc: value.map(str::to_owned),
        };
        assert!(minimum_os(&doc, &facts("linux", Some("2.39"))).is_ok());
        assert_eq!(
            reason(minimum_os(&doc, &facts("linux", Some("2.31")))),
            Reason::MinimumOs
        );
        assert!(minimum_os(&doc, &facts("windows", Some("10.0.22631"))).is_ok());
        assert_eq!(
            reason(minimum_os(&doc, &facts("windows", Some("10.0.17763")))),
            Reason::MinimumOs
        );
        assert_eq!(
            reason(minimum_os(&doc, &facts("macos", Some("13.6")))),
            Reason::MinimumOs
        );
        assert!(minimum_os(&doc, &facts("linux", None)).is_ok());
    }

    #[test]
    fn row_7_no_fire_for_the_target_is_refused() {
        let doc = release(Channel::Edge, 10, "0.7.0-edge.10");
        let files = files_for(&doc, TARGET, &[ArtifactKind::Cli, ArtifactKind::Helper]).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(
            reason(files_for(
                &doc,
                "aarch64-apple-darwin",
                &[ArtifactKind::Cli]
            )),
            Reason::NoReleaseForTarget
        );
    }

    #[test]
    fn row_8_the_bundles_of_another_release_are_refused() {
        let keys = keys();
        let mut doc = release(Channel::Edge, 10, "0.7.0-edge.10");
        sign_release(&mut doc, 1);
        let bytes = serde_json::to_vec(&doc).unwrap();
        let verified = read_release(&bytes, None, Channel::Edge, trusting(&keys)).unwrap();
        let mut bundles = BundlesManifest {
            schema_version: 1,
            product: PRODUCT.to_owned(),
            version: doc.version.clone(),
            channel: doc.channel,
            sequence: doc.sequence,
            release_sha256: verified.sha256.clone(),
            signed: true,
            bundles: vec![BundleArtifact {
                kind: BundleKind::Package,
                format: BundleFormat::TarGz,
                target: TARGET.to_owned(),
                os: "linux".to_owned(),
                arch: "x86_64".to_owned(),
                file: "p.tar.gz".to_owned(),
                bytes: 1,
                sha256: "a".repeat(64),
            }],
            signatures: Vec::new(),
        };
        let payload = payload(&bundles).unwrap();
        bundles
            .signatures
            .push(crate::verify::sign(&payload, &[1; 32]));
        let good = serde_json::to_vec(&bundles).unwrap();
        assert!(read_bundles(&good, None, &verified, trusting(&keys)).is_ok());

        let mut other = bundles.clone();
        other.release_sha256 = "0".repeat(64);
        assert_eq!(
            reason(read_bundles(
                &serde_json::to_vec(&other).unwrap(),
                None,
                &verified,
                trusting(&keys)
            )),
            Reason::BundlesMismatch
        );
    }
}
