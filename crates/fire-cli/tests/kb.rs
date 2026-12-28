// SPDX-License-Identifier: Apache-2.0
//! `fire kb` against a real bundle and a temporary state root (spec F03, A-F03-23 and A-F03-24).
//!
//! The bundle is built with `fire-kb`'s own builder, so these tests prove the command line and
//! not the format; `fire-kb`'s `tests/real_tools.rs` proves the format against the knowledge
//! base's own compiler.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::{Command, Output, Stdio};

use fire_kb::test_support::BundleBuilder;
use serde_json::Value;

/// A `fire` command with the variables that could point at a real state root removed.
fn fire() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fire"));
    command
        .env_remove("FIRE_STATE_DIR")
        .env_remove("FIRE_SCOPE")
        .stdin(Stdio::null());
    command
}

fn run(args: &[&str], root: &Path) -> Output {
    fire()
        .args(args)
        .arg("--state-dir")
        .arg(root)
        .output()
        .unwrap()
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("the process exited by itself")
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn json(output: &Output) -> Value {
    let text = stdout(output);
    assert_eq!(
        text.trim_end().lines().count(),
        1,
        "one line expected: {text:?}"
    );
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("not JSON ({error}): {text:?}"))
}

/// A temporary state root, a compiled bundle beside it, and the keys that verify it.
struct Fixture {
    _work: tempfile::TempDir,
    root: std::path::PathBuf,
    bundle: std::path::PathBuf,
    keys: std::path::PathBuf,
}

fn fixture() -> Fixture {
    fixture_of(BundleBuilder::in_date())
}

fn fixture_of(builder: BundleBuilder) -> Fixture {
    let work = tempfile::tempdir().unwrap();
    let root = work.path().join("state");
    let bundle = work.path().join("bundle");
    let keys = work.path().join("keys");

    // In date by the real clock, because the binary these tests run reads the real clock.
    let built = builder.build();
    built.write_to(&bundle).unwrap();
    std::fs::create_dir_all(&keys).unwrap();
    // The builder's keys verify the bundle; writing their public halves out is how a contributor
    // points Fire at a bundle they compiled and signed themselves (spec F03, D-F03-13).
    std::fs::write(
        keys.join("dev-local.pub"),
        fire_kb::test_support::TestKey::from_seed(11).public_file(),
    )
    .unwrap();

    assert_eq!(code(&run(&["state", "init"], &root)), 0);
    Fixture {
        _work: work,
        root,
        bundle,
        keys,
    }
}

fn sync(fixture: &Fixture, extra: &[&str]) -> Output {
    let mut args: Vec<&str> = vec![
        "kb",
        "sync",
        "--kb-source",
        fixture.bundle.to_str().unwrap(),
        "--kb-keys",
        fixture.keys.to_str().unwrap(),
    ];
    args.extend_from_slice(extra);
    run(&args, &fixture.root)
}

#[test]
fn sync_verifies_a_bundle_and_status_then_shows_it() {
    let fixture = fixture();
    let output = sync(&fixture, &["--json"]);
    assert_eq!(code(&output), 0, "{}", stdout(&output));
    let document = json(&output);
    assert_eq!(document["synced"], true);
    assert_eq!(document["changed"], true);
    assert_eq!(document["release"], 7);
    assert_eq!(document["channel"], "edge");
    assert_eq!(document["trust"], "development");
    assert_eq!(document["posture"], "fresh");

    let output = run(&["kb", "status", "--json"], &fixture.root);
    assert_eq!(code(&output), 0);
    let document = json(&output);
    assert_eq!(document["release"], 7);
    assert_eq!(document["posture"], "fresh");
    assert_eq!(document["allows_system_steps"], true);
    assert_eq!(document["counts"]["articles"], 5);
    assert_eq!(document["major"], 1);

    // The release is on disk where the spec says, and `current.json` names it.
    let release = fixture.root.join("kb").join("releases").join("7");
    assert!(release.join("index").join("articles.json").is_file());
    assert!(release.join("manifest.json").is_file());
    assert!(fixture.root.join("kb").join("current.json").is_file());
    // A development acceptance does not raise the anti-rollback floor.
    assert!(!fixture.root.join("kb").join("trust.json").exists());
}

/// `--candidates` on a release with no tier syncs the release all the same, reports it, and says
/// nothing of candidates.
#[test]
fn asking_for_candidates_of_a_release_without_them_syncs_it_all_the_same() {
    let fixture = fixture();
    let output = sync(&fixture, &["--candidates", "--json"]);
    assert_eq!(code(&output), 0, "{}", stdout(&output));
    let document = json(&output);
    assert_eq!(document["synced"], true);
    assert_eq!(document["release"], 7);
    assert!(document["candidates"].is_null(), "{document}");
}

/// Spec F15 A-F15-37, F03 A-F03-40: a test build of the knowledge base is read as any release,
/// and its status says so in a line of its own; another release prints no such line.
#[test]
fn a_test_build_is_named_by_the_status_and_no_other_release_is() {
    let fixture = fixture();
    assert_eq!(code(&sync(&fixture, &[])), 0);
    let output = run(&["kb", "status"], &fixture.root);
    assert_eq!(code(&output), 0);
    assert!(
        !stdout(&output).contains("test build:"),
        "{}",
        stdout(&output)
    );
    assert!(json(&run(&["kb", "status", "--json"], &fixture.root))["test_build"].is_null());

    let fixture = fixture_of(
        BundleBuilder::in_date().with_file(
            fire_kb::release::TEST_BUILD_MARK,
            b"A test build: the test models laid over the catalogue.
"
            .to_vec(),
        ),
    );
    let output = sync(&fixture, &[]);
    assert_eq!(code(&output), 0, "{}", stdout(&output));
    let output = run(&["kb", "status"], &fixture.root);
    assert_eq!(code(&output), 0);
    let text = stdout(&output);
    let signed = text.find("signed by:").unwrap();
    let named = text
        .find("test build:     yes")
        .unwrap_or_else(|| panic!("{text}"));
    assert!(signed < named, "{text}");
    assert_eq!(
        json(&run(&["kb", "status", "--json"], &fixture.root))["test_build"],
        true
    );
}

#[test]
fn syncing_the_same_bundle_again_changes_nothing() {
    let fixture = fixture();
    assert_eq!(code(&sync(&fixture, &["--json"])), 0);
    // The release in use is left where it is, not written again (spec F12, D-F12-88): another
    // process may be reading it — here, a file of it held open, which on Windows keeps its folder
    // from being renamed — and it is untouched.
    let manifest = fixture
        .root
        .join("kb")
        .join("releases")
        .join("7")
        .join("manifest.json");
    let written = std::fs::metadata(&manifest).unwrap().modified().unwrap();
    let held = std::fs::File::open(&manifest).unwrap();
    let output = sync(&fixture, &["--json"]);
    drop(held);
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(json(&output)["changed"], false);
    assert_eq!(
        std::fs::metadata(&manifest).unwrap().modified().unwrap(),
        written
    );
}

#[test]
fn search_returns_labelled_snippets_inside_the_budget() {
    let fixture = fixture();
    assert_eq!(code(&sync(&fixture, &[])), 0);

    let output = run(
        &["kb", "search", "reinstall the engine", "--json"],
        &fixture.root,
    );
    assert_eq!(code(&output), 0);
    let document = json(&output);
    assert_eq!(document["budget"], 900);
    assert!(document["tokens"].as_u64().unwrap() <= 900);
    let snippets = document["snippets"].as_array().unwrap();
    assert_ne!(snippets.len(), 0);
    assert!(snippets.len() <= 3);
    for snippet in snippets {
        assert!(snippet["article_id"].is_string());
        assert!(snippet["text"].is_string());
        assert!(snippet["tokens"].is_number());
    }

    // A smaller budget is honoured, and a section is left out whole rather than cut.
    let output = run(
        &[
            "kb",
            "search",
            "reinstall the engine",
            "--budget",
            "20",
            "--json",
        ],
        &fixture.root,
    );
    assert_eq!(code(&output), 0);
    let document = json(&output);
    assert!(document["tokens"].as_u64().unwrap() <= 20);
}

#[test]
fn show_prints_one_article_and_an_unknown_id_is_a_usage_error() {
    let fixture = fixture();
    assert_eq!(code(&sync(&fixture, &[])), 0);

    let output = run(&["kb", "show", "engine.example", "--json"], &fixture.root);
    assert_eq!(code(&output), 0);
    let document = json(&output);
    assert_eq!(document["id"], "engine.example");
    assert_eq!(document["type"], "engine");
    assert!(document["sections"].as_array().unwrap().len() >= 2);

    let output = run(&["kb", "show", "engine.nothing", "--json"], &fixture.root);
    assert_eq!(code(&output), 2);
    assert_eq!(json(&output)["error"]["code"], "usage");
}

#[test]
fn verify_re_checks_what_is_on_disk() {
    let fixture = fixture();
    assert_eq!(code(&sync(&fixture, &[])), 0);

    let output = run(
        &[
            "kb",
            "verify",
            "--kb-keys",
            fixture.keys.to_str().unwrap(),
            "--json",
        ],
        &fixture.root,
    );
    assert_eq!(code(&output), 0, "{}", stdout(&output));
    let document = json(&output);
    assert_eq!(document["verified"], true);
    assert_eq!(document["release"], 7);
    assert_eq!(document["files"], 15);

    // A changed file on disk is caught by the per-file hashes.
    let article = fixture
        .root
        .join("kb")
        .join("releases")
        .join("7")
        .join("index")
        .join("articles.json");
    let mut bytes = std::fs::read(&article).unwrap();
    bytes[0] ^= 0x01;
    std::fs::write(&article, bytes).unwrap();

    let output = run(
        &[
            "kb",
            "verify",
            "--kb-keys",
            fixture.keys.to_str().unwrap(),
            "--json",
        ],
        &fixture.root,
    );
    assert_eq!(code(&output), 21);
    let document = json(&output);
    assert_eq!(document["error"]["code"], "kb_integrity");
    assert_eq!(document["error"]["reason"], "FILE_HASH_MISMATCH");
}

#[test]
fn a_tampered_bundle_is_refused_with_its_reason_code() {
    let fixture = fixture();
    let archive = fixture.bundle.join("kb-1-edge-7.tar.zst");
    let mut bytes = std::fs::read(&archive).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x01;
    std::fs::write(&archive, bytes).unwrap();

    let output = sync(&fixture, &["--json"]);
    assert_eq!(code(&output), 21);
    let document = json(&output);
    assert_eq!(document["error"]["code"], "kb_integrity");
    assert_eq!(document["error"]["reason"], "BUNDLE_HASH_MISMATCH");
    assert_eq!(document["error"]["exit_code"], 21);
    // Nothing reached the state root.
    assert!(!fixture.root.join("kb").join("current.json").exists());
}

#[test]
fn a_bundle_signed_by_a_key_fire_does_not_know_is_refused() {
    let fixture = fixture();
    // Without --kb-keys, Fire uses the keys compiled into it, and the test bundle was signed by
    // a throw-away one.
    let output = run(
        &[
            "kb",
            "sync",
            "--kb-source",
            fixture.bundle.to_str().unwrap(),
            "--json",
        ],
        &fixture.root,
    );
    assert_eq!(code(&output), 21);
    assert_eq!(json(&output)["error"]["reason"], "UNKNOWN_KEY");
}

/// Without `--kb-source`, the sync goes to the network (spec F03, D-F03-14).
///
/// What it finds there is not this test's business: the release host may ask for a token, and a
/// build machine may have no route out at all. So this asserts the one thing that must
/// hold — the attempt was made — rather than a particular answer from a server. It holds on every
/// channel: Fire trusts the keys of each (D-F03-3), so none is refused before the fetch.
#[cfg(feature = "net")]
#[test]
fn without_a_source_the_sync_goes_to_the_network_on_every_channel() {
    for channel in ["edge", "beta", "stable"] {
        let fixture = fixture();
        let output = run(
            &["kb", "sync", "--channel", channel, "--json"],
            &fixture.root,
        );
        // A machine that can reach a published release and is entitled to it syncs: a pass.
        if code(&output) == 0 {
            continue;
        }
        assert_eq!(code(&output), 22, "{channel}: {}", stdout(&output));
        let document = json(&output);
        assert_eq!(document["error"]["code"], "kb_unavailable", "{channel}");
        assert_ne!(
            document["error"]["reason"], "TRANSPORT_UNAVAILABLE",
            "the transport is built in, so a failure here must come from the fetch itself"
        );
        assert_ne!(
            document["error"]["reason"], "NO_TRUSTED_KEYS",
            "Fire holds the keys of `{channel}`, so it must get as far as the fetch"
        );
    }
}

/// These tests run the binary, and the binary reads the real clock.
///
/// A bundle built with the builder's fixed window expires on a fixed day, so a test that syncs
/// one through the binary passes until that morning and fails from then on, in every pull
/// request, for a reason none of them caused. That was true of this file until the day it was
/// noticed, thirteen days before it would have gone off. This reads the file's own text so that
/// it cannot come back unseen.
#[test]
fn no_bundle_in_this_file_is_built_with_a_window_that_runs_out() {
    let source = include_str!("kb.rs");
    // Written in two halves so that this test does not find itself.
    let fixed_window = concat!("BundleBuilder", "::new()");
    assert!(
        !source.contains(fixed_window),
        "a bundle here is built with the fixed window; use `BundleBuilder::in_date()`, because \
         the binary these tests run checks expiry against the real clock"
    );
}

/// A `beta` or `stable` release signed by keys Fire does not hold is refused for its signature
/// (spec F03, D-F03-5): the channel is one this build can use, and the release is not one it trusts.
#[test]
fn a_beta_or_stable_release_signed_by_strangers_is_refused_for_its_key() {
    use fire_types::Channel;
    use fire_types::kb::SignerRole;
    for channel in [Channel::Beta, Channel::Stable] {
        let fixture = fixture_of(
            BundleBuilder::in_date()
                .channel(channel)
                .roles(&[SignerRole::Maintainer, SignerRole::Ci]),
        );
        let output = run(
            &[
                "kb",
                "sync",
                "--channel",
                channel.as_str(),
                "--kb-source",
                fixture.bundle.to_str().unwrap(),
                "--json",
            ],
            &fixture.root,
        );
        assert_eq!(code(&output), 21, "{channel:?}: {}", stdout(&output));
        assert_eq!(
            json(&output)["error"]["reason"],
            "UNKNOWN_KEY",
            "{channel:?}"
        );
    }
}

/// The answer a build without the transport gives (spec F03, D-F03-14).
///
/// No target needs this today — all six link the stack — but the fallback is a promise, so it
/// is tested rather than assumed.
#[cfg(not(feature = "net"))]
#[test]
fn without_a_transport_the_sync_names_the_override() {
    let fixture = fixture();
    let output = run(&["kb", "sync", "--json"], &fixture.root);
    assert_eq!(code(&output), 22);
    let document = json(&output);
    assert_eq!(document["error"]["code"], "kb_unavailable");
    assert_eq!(document["error"]["reason"], "TRANSPORT_UNAVAILABLE");
    assert!(
        document["error"]["message"]
            .as_str()
            .unwrap()
            .contains("--kb-source")
    );
}

#[test]
fn an_unsynced_root_says_so_and_every_read_leaves_it_alone() {
    let work = tempfile::tempdir().unwrap();
    let root = work.path().join("state");
    assert_eq!(code(&run(&["state", "init"], &root)), 0);

    for args in [
        vec!["kb", "status", "--json"],
        vec!["kb", "class", "--json"],
        vec!["kb", "search", "anything", "--json"],
        vec!["kb", "show", "engine.example", "--json"],
        vec!["kb", "verify", "--json"],
    ] {
        let output = run(&args, &root);
        assert_eq!(code(&output), 20, "{args:?}");
        assert_eq!(json(&output)["error"]["code"], "kb_not_synced", "{args:?}");
    }
    assert!(!root.join("kb").exists(), "a read creates nothing");
}

#[test]
fn class_derives_this_machine_from_the_releases_rules_in_both_forms() {
    let fixture = fixture();
    assert_eq!(code(&sync(&fixture, &[])), 0);

    let output = run(&["kb", "class", "--json"], &fixture.root);
    assert_eq!(code(&output), 0, "{}", stdout(&output));
    let document = json(&output);
    assert_eq!(document["release"], 7);
    assert_eq!(document["rules_version"], 1);
    // Which rules produced the answer is part of the answer: the same machine is a different
    // class under a different rule set.
    assert!(document["best_device_id"].is_string());
    assert!(document["hardware_class"].is_string());
    assert!(document["usable_model_memory_rule"].is_string());
    assert!(document["tags"].is_array());
    assert_eq!(document["profile"]["probed"]["depth"], "fast");

    let output = run(&["kb", "class"], &fixture.root);
    assert_eq!(code(&output), 0);
    let text = stdout(&output);
    for line in [
        "hardware class:",
        "family:",
        "tier:",
        "best device:",
        "usable memory:",
        "tags:",
        "derived by:",
    ] {
        assert!(text.contains(line), "{line} missing from {text:?}");
    }
    assert!(
        text.contains("by the `"),
        "the rule that answered is named: {text:?}"
    );
}

#[test]
fn class_reads_a_recorded_profile_and_refuses_one_that_is_not() {
    let fixture = fixture();
    assert_eq!(code(&sync(&fixture, &[])), 0);

    // `fire probe --out` writes it, and `fire kb class --profile` reads the same document, so a
    // class can be re-derived from a machine that is not the one in front of you.
    let saved = fixture.root.parent().unwrap().join("profile.json");
    let output = fire()
        .args(["probe", "--out"])
        .arg(&saved)
        .arg("--state-dir")
        .arg(&fixture.root)
        .output()
        .unwrap();
    assert_eq!(code(&output), 0, "{}", stdout(&output));

    let output = run(
        &[
            "kb",
            "class",
            "--profile",
            saved.to_str().unwrap(),
            "--json",
        ],
        &fixture.root,
    );
    assert_eq!(code(&output), 0, "{}", stdout(&output));
    let document = json(&output);
    assert_eq!(document["profile"]["file"]["path"], saved.to_str().unwrap());
    assert!(document["profile"]["file"]["captured_at"].is_string());

    let rubbish = fixture.root.parent().unwrap().join("rubbish.json");
    std::fs::write(&rubbish, "{\"not\": \"a profile\"}").unwrap();
    let output = run(
        &[
            "kb",
            "class",
            "--profile",
            rubbish.to_str().unwrap(),
            "--json",
        ],
        &fixture.root,
    );
    assert_eq!(code(&output), 2);
    assert_eq!(json(&output)["error"]["code"], "usage");
}

#[test]
fn a_knowledge_base_checkout_is_refused_with_what_to_do_about_it() {
    let fixture = fixture();
    let checkout = fixture.bundle.parent().unwrap().join("checkout");
    std::fs::create_dir_all(checkout.join("schema").join("1")).unwrap();
    std::fs::create_dir_all(checkout.join("tools").join("src")).unwrap();

    let output = run(
        &[
            "kb",
            "sync",
            "--kb-source",
            checkout.to_str().unwrap(),
            "--kb-keys",
            fixture.keys.to_str().unwrap(),
            "--json",
        ],
        &fixture.root,
    );
    assert_eq!(code(&output), 21);
    let document = json(&output);
    assert_eq!(document["error"]["reason"], "SOURCE_NOT_COMPILED");
    assert!(
        document["error"]["message"]
            .as_str()
            .unwrap()
            .contains("kb compile")
    );
}

#[test]
fn development_keys_are_refused_without_a_source() {
    let fixture = fixture();
    let output = run(
        &[
            "kb",
            "sync",
            "--kb-keys",
            fixture.keys.to_str().unwrap(),
            "--json",
        ],
        &fixture.root,
    );
    assert_eq!(code(&output), 2, "{}", stdout(&output));
    assert_eq!(json(&output)["error"]["code"], "usage");
}

#[test]
fn every_kb_command_prints_one_json_document_for_success_and_for_failure() {
    let fixture = fixture();
    assert_eq!(code(&sync(&fixture, &[])), 0);
    for args in [
        vec!["kb", "status", "--json"],
        vec!["kb", "search", "engine", "--json"],
        vec!["kb", "show", "engine.example", "--json"],
        vec!["kb", "show", "engine.nothing", "--json"],
    ] {
        let output = run(&args, &fixture.root);
        let _ = json(&output);
    }
}
