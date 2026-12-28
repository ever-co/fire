// SPDX-License-Identifier: Apache-2.0
//! A bundle compiled by the knowledge base's **own** tools (spec F03, A-F03-1).
//!
//! `tests/trust_boundary.rs` proves every refusal with this crate's bundle builder, which has to
//! be right about the format for the proof to mean anything. This test closes that circle: it
//! runs `ever-co/fire-kb`'s `kb` binary over that repository's fixture tree, signs the manifest
//! with a throw-away key, and verifies the result here. If the two implementations ever disagree
//! about the format, this fails.
//!
//! It is **skipped with a printed notice** unless both are given, because this repository's
//! pipeline has one checkout and cannot build a second workspace:
//!
//! ```text
//! FIRE_KB_BIN=<path to the built kb binary> \
//! FIRE_KB_REPO=<path to an ever-co/fire-kb checkout> \
//!   cargo test -p fire-kb --test real_tools -- --nocapture
//! ```
//!
//! Nothing is ever written into that checkout: the fixture tree is copied into a temporary
//! folder first, and every output goes beside the copy.

// A test binary prints its notices: `print_stdout` is denied for product code, and this is how a
// skipped test says why it skipped.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::path::{Path, PathBuf};
use std::process::Command;

use fire_kb::keys::TrustedKeys;
use fire_kb::source::FetchedContent;
use fire_kb::{BundleSource, Content, DirSource, Limits, Request, verify};
use fire_types::Channel;
use fire_types::kb::SignerRole;

/// 2026-11-12T09:00:00Z: the same fixed commit time the knowledge base's own tests use, so the
/// compiled bundle is byte-identical from one run to the next.
const SOURCE_DATE_EPOCH: i64 = 1_794_474_000;
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const RELEASE: u64 = 7;

/// The `kb` binary and a checkout, when both were given.
fn given() -> Option<(PathBuf, PathBuf)> {
    let binary = PathBuf::from(std::env::var_os("FIRE_KB_BIN")?);
    let repo = PathBuf::from(std::env::var_os("FIRE_KB_REPO")?);
    if !binary.is_file() {
        println!("skipped: FIRE_KB_BIN is not a file: {}", binary.display());
        return None;
    }
    if !repo.join("schema").join("1").is_dir() {
        println!(
            "skipped: FIRE_KB_REPO does not look like a knowledge-base checkout: {}",
            repo.display()
        );
        return None;
    }
    Some((binary, repo))
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn run(binary: &Path, arguments: &[&str]) {
    let output = Command::new(binary)
        .args(arguments)
        .output()
        .unwrap_or_else(|error| panic!("running {}: {error}", binary.display()));
    assert!(
        output.status.success(),
        "`kb {}` failed:\n{}{}",
        arguments.join(" "),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Compiles and signs the knowledge base's own fixture tree; gives back (output, keys).
fn compile_and_sign(binary: &Path, repo: &Path, work: &Path) -> (PathBuf, PathBuf) {
    // The fixture tree is copied out of the checkout; the checkout itself is never written to.
    let sources = work.join("kb");
    copy_dir(
        &repo
            .join("tools")
            .join("tests")
            .join("fixtures")
            .join("valid")
            .join("base"),
        &sources,
    );
    let out = work.join("out");
    let keys_dir = work.join("keys");

    run(
        binary,
        &[
            "compile",
            "--channel",
            "edge",
            "--root",
            &sources.display().to_string(),
            "--out",
            &out.display().to_string(),
            "--release",
            &RELEASE.to_string(),
            "--commit",
            COMMIT,
            "--source-date-epoch",
            &SOURCE_DATE_EPOCH.to_string(),
        ],
    );
    run(
        binary,
        &[
            "keygen",
            "--out-dir",
            &keys_dir.display().to_string(),
            "--name",
            "dev-local",
        ],
    );
    run(
        binary,
        &[
            "sign",
            "--manifest",
            &out.join("manifest.json").display().to_string(),
            "--role",
            "dev",
            "--key-file",
            &keys_dir.join("dev-local.key").display().to_string(),
        ],
    );

    // What the compiler wrote is what this crate expects to find.
    for asset in [
        "manifest.json".to_owned(),
        "manifest.json.minisig".to_owned(),
        "latest.json".to_owned(),
        format!("kb-1-edge-{RELEASE}.tar.zst"),
    ] {
        assert!(out.join(&asset).is_file(), "{asset} is missing");
    }
    (out, keys_dir)
}

#[test]
fn a_bundle_the_knowledge_bases_own_tools_compiled_verifies_here() {
    let Some((binary, repo)) = given() else {
        println!(
            "skipped: set FIRE_KB_BIN and FIRE_KB_REPO to run the knowledge base's own compiler \
             against this verifier (spec F03, A-F03-1)"
        );
        return;
    };
    let work = tempfile::tempdir().unwrap();
    let (out, keys_dir) = compile_and_sign(&binary, &repo, work.path());

    let keys = TrustedKeys::from_dir(&keys_dir).expect("the throw-away public key reads");
    let source = DirSource::open(&out).expect("the compiled output is recognised");
    let fetched = source
        .fetch(Channel::Edge, 1, RELEASE)
        .expect("the directory source reads it");
    let archive = match &fetched.content {
        FetchedContent::Archive(bytes) => bytes.clone(),
        FetchedContent::Files(_) => panic!("a compiled output is an archive"),
    };
    let request = |content| Request {
        manifest_bytes: &fetched.manifest_bytes,
        signature_text: fetched.signature_text.as_deref(),
        keys: &keys,
        channel: Channel::Edge,
        now: SOURCE_DATE_EPOCH + 86_400,
        floor: None,
        fire_version: "0.1.0",
        content,
        limits: Limits::default(),
    };

    let verified = verify(request(Content::Archive(&archive)))
        .unwrap_or_else(|reason| panic!("the real tools' bundle must verify: {reason}"));
    assert_eq!(verified.manifest.release, RELEASE);
    assert_eq!(verified.manifest.channel, Channel::Edge);
    assert_eq!(verified.roles, vec![SignerRole::Dev]);
    assert_eq!(verified.manifest.source.commit, COMMIT);

    // All fourteen indices are there and parse against this crate's types.
    for name in fire_types::kb::INDEX_NAMES {
        assert!(
            verified.files.contains_key(&name.bundle_path()),
            "{name} is missing from the real bundle"
        );
    }
    let release = fire_kb::release::Release::load(
        verified.manifest.clone(),
        verified.manifest_sha256.clone(),
        &verified.files,
    )
    .unwrap_or_else(|error| panic!("the real bundle's indices must load: {error}"));

    assert_ne!(release.articles().len(), 0);
    assert_ne!(release.recipes().len(), 0);
    assert_ne!(release.artifacts().len(), 0);
    assert!(
        release.class_rules().is_some(),
        "the fixture ships class rules"
    );
    assert!(
        release.host_policy().is_some(),
        "the fixture ships a host policy"
    );
    println!(
        "verified the real tools' bundle: release {}, {} articles, {} recipes, {} pins",
        release.release(),
        release.articles().len(),
        release.recipes().len(),
        release.artifacts().len()
    );

    // And one tamper, against the real bundle rather than a built one.
    let mut broken = archive.clone();
    let middle = broken.len() / 2;
    broken[middle] ^= 0x01;
    let error = verify(request(Content::Archive(&broken))).unwrap_err();
    assert_eq!(error.code(), "BUNDLE_HASH_MISMATCH");
}
