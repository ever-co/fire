// SPDX-License-Identifier: Apache-2.0
//! Verifying a knowledge-base release (spec F03, §3.6).
//!
//! Fifteen checks, in one order, failing closed on the first problem, with one typed reason per
//! failure. Nothing is written anywhere by this module: it takes bytes and gives back either a
//! [`Verified`] release held in memory or the reason it was refused. Whoever calls it decides what
//! to do with the result, and [`crate::store`] is the only thing that puts it on disk.

use std::collections::{BTreeMap, BTreeSet};

use fire_types::Channel;
use fire_types::kb::{BundleManifest, SignaturePolicy, SignerRole, TrustLevel};
use sha2::{Digest, Sha256};

use crate::archive::{self, Limits};
use crate::error::RejectReason;
use crate::keys::{TrustedKeys, accepted_role_sets, policy_sentence};
use crate::minisign::{self, SignatureBlock};

/// A day of clock skew is tolerated on `created`: a machine whose clock is a little fast must
/// still sync, and a machine whose clock is wildly wrong must not accept a release from the
/// future (spec F03, D-F03-7).
const CLOCK_SKEW_SECONDS: i64 = 86_400;

/// Where the files being verified come from.
pub enum Content<'a> {
    /// The archive's bytes. Its size and hash are checked against the manifest before it is
    /// unpacked, which is what `bundle` in the manifest is for.
    Archive(&'a [u8]),
    /// Files already on disk, read by the caller. The archive checks are not applicable; every
    /// file hash and the unlisted-file check still are.
    Files(BTreeMap<String, Vec<u8>>),
}

/// What to verify.
pub struct Request<'a> {
    /// `manifest.json`, exactly as it was received. Fire hashes the bytes it was given and never
    /// re-serialises them (spec F03, Q-F03-9).
    pub manifest_bytes: &'a [u8],
    /// `manifest.json.minisig`, or `None` when there is none.
    pub signature_text: Option<&'a str>,
    /// The keys this verification may use.
    pub keys: &'a TrustedKeys,
    /// The channel that was asked for.
    pub channel: Channel,
    /// Now, in seconds since the Unix epoch.
    pub now: i64,
    /// The highest release accepted on this channel so far, if any.
    pub floor: Option<u64>,
    /// This build of Fire's version, for `min_fire_version`.
    pub fire_version: &'a str,
    /// The archive or the files.
    pub content: Content<'a>,
    /// What the reader accepts.
    pub limits: Limits,
}

/// A release that passed every check.
#[derive(Debug)]
pub struct Verified {
    /// The manifest, parsed.
    pub manifest: BundleManifest,
    /// The manifest's exact bytes, so the release can be stored as it was verified and
    /// re-verified later without a re-serialisation changing them (spec F03, Q-F03-9).
    pub manifest_bytes: Vec<u8>,
    /// The signature file that proved it, kept beside the release for `fire kb verify`.
    pub signature_text: Option<String>,
    /// The manifest's own SHA-256, for the lexical cache's key and for `latest.json`.
    pub manifest_sha256: String,
    /// The roles whose signatures verified.
    pub roles: Vec<SignerRole>,
    /// How the signatures were trusted.
    pub trust: TrustLevel,
    /// Every file of the release, path → bytes.
    pub files: BTreeMap<String, Vec<u8>>,
}

/// Verifies a release, failing closed on the first problem (spec F03, §3.6).
pub fn verify(request: Request) -> Result<Verified, RejectReason> {
    // 1 and 2: the manifest reads, and its schema is a major this Fire supports.
    let manifest = parse_manifest(request.manifest_bytes)?;
    check_schema(&manifest)?;

    // 3 and 4: the channel and the recorded policy, before any signature work.
    check_channel(&manifest, request.channel)?;
    check_recorded_policy(&manifest, request.channel)?;

    // 5 and 6: the signatures, and the channel's policy over the roles they prove.
    let roles = check_signatures(
        request.manifest_bytes,
        request.signature_text,
        request.keys,
        &manifest,
        request.channel,
    )?;

    // 7, 8 and 9: freshness, anti-rollback, and the minimum Fire version.
    check_freshness(&manifest, request.now)?;
    check_rollback(&manifest, request.floor)?;
    check_fire_version(&manifest, request.fire_version)?;

    // 10 and 11: the archive, checked whole before anything is unpacked.
    let files = match request.content {
        Content::Archive(archive_bytes) => {
            check_archive(&manifest, archive_bytes)?;
            archive::unpack(archive_bytes, request.limits)?
        }
        Content::Files(files) => files,
    };

    // 12, 13 and 14: every listed file, nothing unlisted, and the artifacts index.
    check_files(&manifest, &files)?;
    check_artifacts_index(&manifest)?;

    Ok(Verified {
        manifest_sha256: sha256_hex(request.manifest_bytes),
        manifest,
        manifest_bytes: request.manifest_bytes.to_vec(),
        signature_text: request.signature_text.map(str::to_owned),
        roles,
        trust: request.keys.level(),
        files,
    })
}

/// The lower-case hexadecimal SHA-256 of some bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn parse_manifest(bytes: &[u8]) -> Result<BundleManifest, RejectReason> {
    // The schema string is read first, from an untyped parse: a manifest of a major this Fire
    // does not know must be refused as that, not as "a field is missing".
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|error| RejectReason::ManifestInvalid(error.to_string()))?;
    let schema = value
        .get("schema")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if !is_supported_schema(schema) {
        return Err(unsupported(schema));
    }
    serde_json::from_value(value).map_err(|error| RejectReason::ManifestInvalid(error.to_string()))
}

fn is_supported_schema(schema: &str) -> bool {
    fire_types::kb::SUPPORTED_SCHEMA_MAJORS
        .iter()
        .any(|major| fire_types::kb::schema_of_major(*major) == schema)
}

fn unsupported(schema: &str) -> RejectReason {
    RejectReason::UnsupportedSchema {
        found: schema.to_owned(),
        supported: fire_types::kb::SUPPORTED_SCHEMA_MAJORS
            .iter()
            .map(|major| fire_types::kb::schema_of_major(*major))
            .collect(),
    }
}

fn check_schema(manifest: &BundleManifest) -> Result<(), RejectReason> {
    if is_supported_schema(&manifest.schema) {
        Ok(())
    } else {
        Err(unsupported(&manifest.schema))
    }
}

fn check_channel(manifest: &BundleManifest, channel: Channel) -> Result<(), RejectReason> {
    if manifest.channel == channel {
        Ok(())
    } else {
        Err(RejectReason::ChannelMismatch {
            expected: channel.as_str().to_owned(),
            found: manifest.channel.as_str().to_owned(),
        })
    }
}

fn check_recorded_policy(manifest: &BundleManifest, channel: Channel) -> Result<(), RejectReason> {
    let expected = SignaturePolicy::for_channel(channel);
    if manifest.signatures.policy == expected {
        Ok(())
    } else {
        Err(RejectReason::PolicyMismatch {
            found: manifest.signatures.policy.as_str().to_owned(),
            expected: expected.as_str().to_owned(),
        })
    }
}

/// Checks every signature block and returns the roles that verified.
fn check_signatures(
    manifest_bytes: &[u8],
    signature_text: Option<&str>,
    keys: &TrustedKeys,
    manifest: &BundleManifest,
    channel: Channel,
) -> Result<Vec<SignerRole>, RejectReason> {
    let text = signature_text.ok_or(RejectReason::SignatureMissing)?;
    let blocks = minisign::parse_blocks(text)
        .map_err(|error| RejectReason::SignatureMalformed(error.to_string()))?;

    let mut verified: BTreeSet<SignerRole> = BTreeSet::new();
    let mut unknown: Vec<String> = Vec::new();
    for block in &blocks {
        let matching = keys.matching(&block.key_id);
        if matching.is_empty() {
            // A release may carry a signature by a key a future Fire knows. That is not a reason
            // to refuse it, as long as the keys this Fire does know satisfy the policy.
            unknown.push(block.key_id_hex());
            continue;
        }
        for (role, key) in matching {
            minisign::verify_block(key, manifest_bytes, block)
                .map_err(|_| RejectReason::BadSignature(key.id_hex()))?;
            check_trusted_comment(block, manifest, role, &key.id_hex())?;
            verified.insert(role);
        }
    }
    if verified.is_empty() && !unknown.is_empty() {
        return Err(RejectReason::UnknownKey(unknown.join(", ")));
    }

    let satisfied = accepted_role_sets(channel)
        .iter()
        .any(|set| set.iter().all(|role| verified.contains(role)));
    if !satisfied {
        return Err(RejectReason::PolicyNotMet {
            channel: channel.as_str().to_owned(),
            have: verified
                .iter()
                .map(|role| role.as_str().to_owned())
                .collect(),
            needs: policy_sentence(channel),
        });
    }
    Ok(verified.into_iter().collect())
}

/// The trusted comment must name this channel and release, and the role Fire trusts the key in.
fn check_trusted_comment(
    block: &SignatureBlock,
    manifest: &BundleManifest,
    role: SignerRole,
    key_id: &str,
) -> Result<(), RejectReason> {
    let names_this_release = block.comment_field("channel") == Some(manifest.channel.as_str())
        && block.comment_field("release") == Some(manifest.release.to_string().as_str());
    if !names_this_release {
        return Err(RejectReason::TrustedCommentMismatch(
            block.trusted_comment.clone(),
        ));
    }
    if let Some(claimed) = block.comment_field("role")
        && claimed != role.as_str()
    {
        return Err(RejectReason::RoleMismatch(format!(
            "key {key_id} is trusted as `{}` and signed as `{claimed}`",
            role.as_str()
        )));
    }
    Ok(())
}

fn check_freshness(manifest: &BundleManifest, now: i64) -> Result<(), RejectReason> {
    let now_text = fire_types::kb::KbTimestamp::from_unix_seconds(now)
        .map_or_else(|| now.to_string(), |at| at.to_string());
    if now >= manifest.expires.unix_seconds() {
        return Err(RejectReason::Expired {
            expires: manifest.expires.to_string(),
            now: now_text,
        });
    }
    if manifest.created.unix_seconds() > now + CLOCK_SKEW_SECONDS {
        return Err(RejectReason::NotYetValid {
            created: manifest.created.to_string(),
            now: now_text,
        });
    }
    Ok(())
}

fn check_rollback(manifest: &BundleManifest, floor: Option<u64>) -> Result<(), RejectReason> {
    // Equal to the floor is accepted: it is the same signed content, and a sync interrupted after
    // the floor rose must be able to finish (spec F03, Q-F03-4).
    match floor {
        Some(floor) if manifest.release < floor => Err(RejectReason::Rollback {
            release: manifest.release,
            floor,
        }),
        _ => Ok(()),
    }
}

fn check_fire_version(manifest: &BundleManifest, running: &str) -> Result<(), RejectReason> {
    if version_at_least(running, &manifest.min_fire_version) {
        Ok(())
    } else {
        Err(RejectReason::FireTooOld {
            needs: manifest.min_fire_version.clone(),
            running: running.to_owned(),
        })
    }
}

/// Whether `running` is at least `needed`, comparing `major.minor.patch` numerically (spec F03,
/// D-F03-55).
///
/// Three numbers, and nothing after them: a channel's suffix takes no part, so `0.2.0`,
/// `0.2.0-beta.3` and `0.2.0-edge.412` all read a release that asks for `0.2.0`, and none of
/// them reads one that asks for `0.2.1`. This is on purpose not the ordering of semantic
/// versions, under which `0.2.0-edge.412` stands before `0.2.0`: an edge build is cut after the
/// number was raised and holds everything the number stands for, and ordered below it the edge
/// channel would refuse the releases made for it. A component that is not a number counts as
/// zero.
fn version_at_least(running: &str, needed: &str) -> bool {
    let parts = |text: &str| -> [u64; 3] {
        let mut out = [0u64; 3];
        for (slot, part) in out.iter_mut().zip(text.split('.')) {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            *slot = digits.parse().unwrap_or(0);
        }
        out
    };
    parts(running) >= parts(needed)
}

fn check_archive(manifest: &BundleManifest, archive_bytes: &[u8]) -> Result<(), RejectReason> {
    if archive_bytes.len() as u64 != manifest.bundle.bytes {
        return Err(RejectReason::BundleMismatch(format!(
            "{} is {} bytes and the manifest signed {}",
            manifest.bundle.name,
            archive_bytes.len(),
            manifest.bundle.bytes
        )));
    }
    if sha256_hex(archive_bytes) != manifest.bundle.sha256.as_str() {
        return Err(RejectReason::BundleMismatch(format!(
            "{} does not match the hash the manifest signed",
            manifest.bundle.name
        )));
    }
    Ok(())
}

fn check_files(
    manifest: &BundleManifest,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<(), RejectReason> {
    let mut listed = BTreeSet::new();
    for file in &manifest.files {
        listed.insert(file.path.as_str());
        let data = files
            .get(&file.path)
            .ok_or_else(|| RejectReason::FileMissing(file.path.clone()))?;
        if data.len() as u64 != file.bytes || sha256_hex(data) != file.sha256.as_str() {
            return Err(RejectReason::FileMismatch(file.path.clone()));
        }
    }
    if let Some(extra) = files.keys().find(|path| !listed.contains(path.as_str())) {
        return Err(RejectReason::UnlistedFile(extra.clone()));
    }
    Ok(())
}

/// The manifest binds the pin list twice: once in `files` and once by name. Both must agree, so a
/// swapped `index/artifacts.json` cannot slip through one of them.
fn check_artifacts_index(manifest: &BundleManifest) -> Result<(), RejectReason> {
    let listed = manifest
        .file(&manifest.artifacts_index.path)
        .map(|file| file.sha256.as_str());
    if listed == Some(manifest.artifacts_index.sha256.as_str()) {
        Ok(())
    } else {
        Err(RejectReason::ArtifactsIndexMismatch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_the_bytes_it_was_given() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(sha256_hex(b"ever fire"), sha256_hex("ever fire".as_bytes()),);
    }

    #[test]
    fn compares_versions_component_by_component() {
        assert!(version_at_least("0.1.0", "0.1.0"));
        assert!(version_at_least("0.2.0", "0.1.9"));
        assert!(version_at_least("1.0.0", "0.99.99"));
        assert!(version_at_least("0.10.0", "0.9.0"), "ten is after nine");
        assert!(version_at_least("0.2.0-rc1", "0.2.0"));
        assert!(!version_at_least("0.1.0", "0.2.0"));
        assert!(!version_at_least("0.1.0", "1.0.0"));
        assert!(version_at_least("0.1.0", "0.1"));
    }

    /// Spec F03, D-F03-55: the floor is three numbers, and a build of any channel is its three
    /// numbers on both sides of it.
    #[test]
    fn a_build_of_any_channel_is_its_three_numbers_on_both_sides_of_the_floor() {
        // A stable build, a beta build, an edge build and a developer's own, of one version.
        for running in ["0.2.0", "0.2.0-beta.3", "0.2.0-edge.412", "0.2.0-dev"] {
            assert!(
                version_at_least(running, "0.2.0"),
                "{running} at its own floor"
            );
            assert!(
                version_at_least(running, "0.1.0"),
                "{running} above an older floor"
            );
            assert!(version_at_least(running, "0.1.99"), "{running}");
            assert!(
                !version_at_least(running, "0.2.1"),
                "{running} under a newer patch"
            );
            assert!(
                !version_at_least(running, "0.3.0"),
                "{running} under a newer minor"
            );
            assert!(
                !version_at_least(running, "1.0.0"),
                "{running} under a newer major"
            );
        }
        // The builds from before the number was raised, whatever their channel and however
        // high the number after it.
        for older in [
            "0.1.0",
            "0.1.0-beta.9",
            "0.1.0-edge.893",
            "0.1.9-edge.99999",
            "0.1.0-dev",
        ] {
            assert!(!version_at_least(older, "0.2.0"), "{older}");
            assert!(version_at_least(older, "0.1.0"), "{older}");
        }
        // The number after a channel's name never counts.
        assert_eq!(
            version_at_least("0.2.0-edge.1", "0.2.0"),
            version_at_least("0.2.0-edge.999999", "0.2.0")
        );
    }

    #[test]
    fn knows_which_schema_majors_this_build_reads() {
        assert!(is_supported_schema("ever-fire/kb@1"));
        assert!(!is_supported_schema("ever-fire/kb@2"));
        assert!(!is_supported_schema(""));
        assert_eq!(unsupported("ever-fire/kb@2").code(), "UNSUPPORTED_SCHEMA");
    }
}
