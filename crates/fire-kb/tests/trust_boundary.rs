// SPDX-License-Identifier: Apache-2.0
//! The trust boundary (spec F03, §3.6 and A-F03-1 … A-F03-13).
//!
//! One good bundle verifies; every way of breaking a bundle is refused, with the reason the two
//! repositories share a name for. Each case builds a real archive, a real manifest and real
//! minisign blocks, so these are not mocks of the checks — they are the checks.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use fire_kb::test_support::{Bundle, BundleBuilder, CREATED, EXPIRES, NOW, Tamper};
use fire_kb::{Content, Limits, Request, TrustLevel, TrustedKeys, verify};
use fire_types::Channel;
use fire_types::kb::{IndexName, SignerRole};
use serde_json::json;

/// A verification request over a built bundle.
fn request<'a>(bundle: &'a Bundle, keys: &'a TrustedKeys) -> Request<'a> {
    Request {
        manifest_bytes: &bundle.manifest_bytes,
        signature_text: Some(&bundle.signature_text),
        keys,
        channel: Channel::Edge,
        now: NOW,
        floor: None,
        fire_version: "0.1.0",
        content: Content::Archive(&bundle.archive),
        limits: Limits::default(),
    }
}

/// The reason a tampered bundle is refused.
fn refusal(tamper: Tamper) -> String {
    let bundle = BundleBuilder::new().tamper(tamper).build();
    let keys = bundle.keys.clone();
    verify(request(&bundle, &keys))
        .err()
        .unwrap_or_else(|| panic!("{tamper:?} was accepted"))
        .code()
        .to_owned()
}

#[test]
fn a_good_bundle_verifies_and_carries_its_release() {
    let bundle = BundleBuilder::new().build();
    let keys = bundle.keys.clone();
    let verified = verify(request(&bundle, &keys)).expect("the bundle verifies");

    assert_eq!(verified.manifest.channel, Channel::Edge);
    assert_eq!(verified.manifest.release, 7);
    assert_eq!(verified.roles, vec![SignerRole::Dev]);
    assert_eq!(verified.trust, TrustLevel::BuiltIn);
    assert_eq!(verified.manifest_sha256, bundle.manifest_sha256);
    assert_eq!(verified.manifest.bundle.name, "kb-1-edge-7.tar.zst");

    // All fourteen indices and the one shipped knowledge-base file are there.
    for name in fire_types::kb::INDEX_NAMES {
        assert!(
            verified.files.contains_key(&name.bundle_path()),
            "{name} is missing"
        );
    }
    assert!(
        verified
            .files
            .contains_key("files/engines/example/proof/one-token.json")
    );
    assert_eq!(verified.files.len(), 15);
}

#[test]
fn a_flipped_byte_in_the_archive_is_refused() {
    assert_eq!(
        refusal(Tamper {
            archive_byte: true,
            ..Tamper::default()
        }),
        "BUNDLE_HASH_MISMATCH"
    );
}

#[test]
fn a_flipped_byte_in_an_unpacked_file_is_refused() {
    assert_eq!(
        refusal(Tamper {
            file_byte: true,
            ..Tamper::default()
        }),
        "FILE_HASH_MISMATCH"
    );
}

#[test]
fn a_flipped_byte_in_the_manifest_is_refused() {
    assert_eq!(
        refusal(Tamper {
            manifest_byte: true,
            ..Tamper::default()
        }),
        "BAD_SIGNATURE"
    );
}

#[test]
fn a_file_the_manifest_does_not_list_is_refused() {
    assert_eq!(
        refusal(Tamper {
            unlisted_file: true,
            ..Tamper::default()
        }),
        "UNLISTED_FILE"
    );
}

#[test]
fn a_listed_file_that_is_not_there_is_refused() {
    assert_eq!(
        refusal(Tamper {
            missing_file: true,
            ..Tamper::default()
        }),
        "FILE_MISSING"
    );
}

#[test]
fn a_swapped_artifacts_index_binding_is_refused() {
    assert_eq!(
        refusal(Tamper {
            artifacts_index: true,
            ..Tamper::default()
        }),
        "ARTIFACTS_INDEX_MISMATCH"
    );
}

#[test]
fn a_trusted_comment_that_names_another_release_is_refused() {
    assert_eq!(
        refusal(Tamper {
            comment_release: true,
            ..Tamper::default()
        }),
        "TRUSTED_COMMENT_MISMATCH"
    );
}

#[test]
fn a_key_that_signs_as_another_role_is_refused() {
    assert_eq!(
        refusal(Tamper {
            comment_role: true,
            ..Tamper::default()
        }),
        "ROLE_MISMATCH"
    );
}

#[test]
fn a_schema_major_this_fire_does_not_read_is_refused_before_anything_else() {
    assert_eq!(
        refusal(Tamper {
            schema_major: true,
            ..Tamper::default()
        }),
        "UNSUPPORTED_SCHEMA"
    );
}

#[test]
fn a_recorded_policy_that_is_not_the_channels_is_refused() {
    assert_eq!(
        refusal(Tamper {
            recorded_policy: true,
            ..Tamper::default()
        }),
        "POLICY_MISMATCH"
    );
}

#[test]
fn a_release_that_needs_a_newer_fire_is_refused() {
    assert_eq!(
        refusal(Tamper {
            min_fire_version: true,
            ..Tamper::default()
        }),
        "FIRE_TOO_OLD"
    );
}

/// Spec F03, D-F03-55: a release that asks for `0.2.0` is read by a stable, a beta and an edge
/// build of `0.2.0`, and refused with `FIRE_TOO_OLD` by every build from before it.
#[test]
fn a_release_that_asks_for_a_version_is_read_by_every_channels_build_of_it() {
    let bundle = BundleBuilder::new().needing_fire("0.2.0").build();
    let keys = bundle.keys.clone();
    let verified_by = |running: &str| {
        fire_kb::verify(Request {
            manifest_bytes: &bundle.manifest_bytes,
            signature_text: Some(&bundle.signature_text),
            keys: &keys,
            channel: Channel::Edge,
            now: NOW,
            floor: None,
            fire_version: running,
            content: Content::Archive(&bundle.archive),
            limits: Limits::default(),
        })
        .map(|verified| verified.manifest.min_fire_version)
        .map_err(|reason| reason.code())
    };
    for running in [
        "0.2.0",
        "0.2.0-beta.3",
        "0.2.0-edge.412",
        "0.3.0-edge.1",
        "1.0.0",
    ] {
        assert_eq!(verified_by(running), Ok("0.2.0".to_owned()), "{running}");
    }
    for running in [
        "0.1.0",
        "0.1.0-beta.9",
        "0.1.0-edge.893",
        "0.1.9-edge.99999",
    ] {
        assert_eq!(verified_by(running), Err("FIRE_TOO_OLD"), "{running}");
    }
}

#[test]
fn a_path_that_leaves_the_release_and_a_link_entry_are_refused() {
    assert_eq!(
        refusal(Tamper {
            traversing_path: true,
            ..Tamper::default()
        }),
        "UNSAFE_PATH"
    );
    assert_eq!(
        refusal(Tamper {
            symbolic_link: true,
            ..Tamper::default()
        }),
        "UNSAFE_ENTRY"
    );
    assert_eq!(
        refusal(Tamper {
            duplicate_entry: true,
            ..Tamper::default()
        }),
        "DUPLICATE_ENTRY"
    );
}

#[test]
fn a_development_signature_is_refused_on_beta_and_accepted_on_edge() {
    // The same release, the same key, two channels.
    let beta = BundleBuilder::new()
        .channel(Channel::Beta)
        .roles(&[SignerRole::Dev])
        .build();
    let keys = beta.keys.clone();
    let error = verify(Request {
        channel: Channel::Beta,
        ..request(&beta, &keys)
    })
    .unwrap_err();
    assert_eq!(error.code(), "SIGNATURE_POLICY_NOT_MET");
    assert!(error.to_string().contains("maintainer + ci"));

    let edge = BundleBuilder::new().roles(&[SignerRole::Dev]).build();
    let keys = edge.keys.clone();
    assert!(verify(request(&edge, &keys)).is_ok());
}

#[test]
fn beta_needs_both_a_maintainer_and_the_ci_key() {
    let only_maintainer = BundleBuilder::new()
        .channel(Channel::Beta)
        .roles(&[SignerRole::Maintainer])
        .build();
    let keys = only_maintainer.keys.clone();
    assert_eq!(
        verify(Request {
            channel: Channel::Beta,
            ..request(&only_maintainer, &keys)
        })
        .unwrap_err()
        .code(),
        "SIGNATURE_POLICY_NOT_MET"
    );

    let both = BundleBuilder::new()
        .channel(Channel::Beta)
        .roles(&[SignerRole::Maintainer, SignerRole::Ci])
        .build();
    let keys = both.keys.clone();
    let verified = verify(Request {
        channel: Channel::Beta,
        ..request(&both, &keys)
    })
    .expect("maintainer + ci verifies on beta");
    assert_eq!(verified.roles, vec![SignerRole::Maintainer, SignerRole::Ci]);
}

#[test]
fn a_release_for_another_channel_is_refused() {
    let beta = BundleBuilder::new()
        .channel(Channel::Beta)
        .roles(&[SignerRole::Maintainer, SignerRole::Ci])
        .build();
    let keys = beta.keys.clone();
    assert_eq!(
        verify(request(&beta, &keys)).unwrap_err().code(),
        "CHANNEL_MISMATCH"
    );
}

#[test]
fn a_key_fire_does_not_know_is_refused_but_an_extra_unknown_key_is_not() {
    let bundle = BundleBuilder::new().build();
    // Fire knows nothing: the one block is by an unknown key.
    let stranger = TrustedKeys::compiled_in(Channel::Edge);
    assert_eq!(
        verify(request(&bundle, &stranger)).unwrap_err().code(),
        "UNKNOWN_KEY"
    );

    // A release signed by a known pair plus a third, unknown key still verifies: it is how a
    // release signed for a newer Fire reaches this one.
    let three = BundleBuilder::new()
        .channel(Channel::Beta)
        .roles(&[SignerRole::Maintainer, SignerRole::Ci, SignerRole::Dev])
        .build();
    let known = TrustedKeys::from_texts(
        [
            (
                SignerRole::Maintainer,
                fire_kb::test_support::TestKey::from_seed(11).public_file(),
            ),
            (
                SignerRole::Ci,
                fire_kb::test_support::TestKey::from_seed(12).public_file(),
            ),
        ]
        .iter()
        .map(|(role, text)| (*role, text.as_str())),
    )
    .unwrap();
    let verified = verify(Request {
        channel: Channel::Beta,
        keys: &known,
        ..request(&three, &known)
    })
    .expect("two known keys satisfy the policy");
    assert_eq!(verified.roles, vec![SignerRole::Maintainer, SignerRole::Ci]);
    assert_eq!(verified.trust, TrustLevel::Development);
}

#[test]
fn an_older_release_than_the_floor_is_refused_and_the_same_one_is_not() {
    let bundle = BundleBuilder::new().release(7).build();
    let keys = bundle.keys.clone();

    let error = verify(Request {
        floor: Some(9),
        ..request(&bundle, &keys)
    })
    .unwrap_err();
    assert_eq!(error.code(), "ROLLBACK");
    assert!(error.to_string().contains("release 7 is older"));

    assert!(
        verify(Request {
            floor: Some(7),
            ..request(&bundle, &keys)
        })
        .is_ok(),
        "the same release as the floor is accepted"
    );
    assert!(
        verify(Request {
            floor: Some(6),
            ..request(&bundle, &keys)
        })
        .is_ok()
    );
}

#[test]
fn an_expired_release_is_refused_and_clock_skew_is_tolerated() {
    let bundle = BundleBuilder::new().build();
    let keys = bundle.keys.clone();

    let error = verify(Request {
        now: EXPIRES,
        ..request(&bundle, &keys)
    })
    .unwrap_err();
    assert_eq!(error.code(), "EXPIRED");

    // Two days before it was made: the machine's clock is wrong, and the release is from the
    // future as far as it can tell.
    let error = verify(Request {
        now: CREATED - 2 * 86_400,
        ..request(&bundle, &keys)
    })
    .unwrap_err();
    assert_eq!(error.code(), "NOT_YET_VALID");

    // Twelve hours of skew is tolerated.
    assert!(
        verify(Request {
            now: CREATED - 12 * 3_600,
            ..request(&bundle, &keys)
        })
        .is_ok()
    );
}

#[test]
fn there_must_be_a_signature_at_all() {
    let bundle = BundleBuilder::new().build();
    let keys = bundle.keys.clone();
    let error = verify(Request {
        signature_text: None,
        ..request(&bundle, &keys)
    })
    .unwrap_err();
    assert_eq!(error.code(), "SIGNATURE_MISSING");

    let error = verify(Request {
        signature_text: Some("not a minisign file\n"),
        ..request(&bundle, &keys)
    })
    .unwrap_err();
    assert_eq!(error.code(), "SIGNATURE_MALFORMED");
}

#[test]
fn the_limits_hold() {
    let bundle = BundleBuilder::new().build();
    let keys = bundle.keys.clone();
    let tight = |limits: Limits| {
        verify(Request {
            limits,
            ..request(&bundle, &keys)
        })
        .unwrap_err()
        .code()
        .to_owned()
    };
    assert_eq!(
        tight(Limits {
            max_archive_bytes: 16,
            ..Limits::default()
        }),
        "TOO_LARGE"
    );
    assert_eq!(
        tight(Limits {
            max_file_bytes: 16,
            ..Limits::default()
        }),
        "TOO_LARGE"
    );
    assert_eq!(
        tight(Limits {
            max_unpacked_bytes: 16,
            ..Limits::default()
        }),
        "TOO_LARGE"
    );
    assert_eq!(
        tight(Limits {
            max_entries: 2,
            ..Limits::default()
        }),
        "TOO_LARGE"
    );
    // The default limits are the knowledge base's own.
    let default = Limits::default();
    assert_eq!(default.max_archive_bytes, 256 * 1024 * 1024);
    assert_eq!(default.max_unpacked_bytes, 1024 * 1024 * 1024);
    assert_eq!(default.max_file_bytes, 128 * 1024 * 1024);
    assert_eq!(default.max_entries, 100_000);
}

#[test]
fn a_manifest_that_is_not_one_is_refused() {
    let bundle = BundleBuilder::new().build();
    let keys = bundle.keys.clone();
    for (bytes, code) in [
        (&b"not json"[..], "MANIFEST_INVALID"),
        (&b"{}"[..], "UNSUPPORTED_SCHEMA"),
        (
            br#"{"schema":"ever-fire/kb@1"}"#.as_slice(),
            "MANIFEST_INVALID",
        ),
    ] {
        let error = verify(Request {
            manifest_bytes: bytes,
            ..request(&bundle, &keys)
        })
        .unwrap_err();
        assert_eq!(error.code(), code, "{}", String::from_utf8_lossy(bytes));
    }
}

#[test]
fn an_already_unpacked_release_is_verified_from_its_files() {
    let bundle = BundleBuilder::new().build();
    let keys = bundle.keys.clone();
    let files = fire_kb::archive::unpack(&bundle.archive, Limits::default()).unwrap();

    let verified = verify(Request {
        content: Content::Files(files.clone()),
        ..request(&bundle, &keys)
    })
    .expect("the files verify on their own");
    assert_eq!(verified.manifest.release, 7);

    // A changed file on disk is still caught: the archive checks are what is skipped, not the
    // per-file hashes.
    let mut broken = files;
    let path = IndexName::Articles.bundle_path();
    broken.get_mut(&path).unwrap()[0] ^= 0x01;
    let error = verify(Request {
        content: Content::Files(broken),
        ..request(&bundle, &keys)
    })
    .unwrap_err();
    assert_eq!(error.code(), "FILE_HASH_MISMATCH");
}

#[test]
fn an_index_may_be_replaced_as_long_as_the_manifest_signs_it() {
    // The builder writes the manifest from whatever it packs, so this proves the opposite of the
    // tamper cases: a *legitimate* change to an index is accepted, and the checks are not simply
    // refusing everything.
    let bundle = BundleBuilder::new()
        .with_index(
            IndexName::Scan,
            &json!({
                "schema": fire_types::kb::KB_SCHEMA,
                "index": "scan",
                "items": [{ "id": "scan.example-store" }]
            }),
        )
        .build();
    let keys = bundle.keys.clone();
    let verified = verify(request(&bundle, &keys)).expect("a re-signed index verifies");
    let scan = verified.files[&IndexName::Scan.bundle_path()].clone();
    assert!(String::from_utf8_lossy(&scan).contains("scan.example-store"));
}
