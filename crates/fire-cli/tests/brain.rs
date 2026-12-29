// SPDX-License-Identifier: Apache-2.0
//! Integration tests for `fire brain` and `fire auth` (spec F07, A-F07-18; spec F08, A-F08-8).
//!
//! They run the built binary against temporary state roots and a recorded knowledge base. None
//! opens a socket, and none reads or writes the real default state root.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

/// A `fire` command with the variables that could point at a real state root removed.
fn fire() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fire"));
    command
        .env_remove("FIRE_STATE_DIR")
        .env_remove("FIRE_SCOPE")
        .env_remove("FIRE_AUTH_ISSUER")
        .env_remove("FIRE_AUTH_PROVIDER")
        .env_remove("FIRE_AUTH_CLIENT_ID")
        .stdin(Stdio::null());
    command
}

fn run(args: &[&str], root: &Path) -> Output {
    run_with(args, root, &[])
}

/// The same, with these environment variables set.
fn run_with(args: &[&str], root: &Path, env: &[(&str, &str)]) -> Output {
    let mut command = fire();
    for (name, value) in env {
        command.env(name, value);
    }
    command
        .args(args)
        .arg("--state-dir")
        .arg(root)
        .output()
        .unwrap()
}

/// Rauthy, the second provider, which has a client for Fire at its default issuer.
const RAUTHY: &[(&str, &str)] = &[("FIRE_AUTH_PROVIDER", "rauthy")];

/// An issuer on this machine where nothing answers: a sign-in gets as far as the network and no
/// further, so no test of the command line reaches out of the machine.
const NOWHERE: &str = "https://127.0.0.1:1";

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
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("not JSON ({e}): {text:?}"))
}

/// The recorded knowledge base, which `--kb-source` reads until the client merges.
fn kb_fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("fire-brain")
        .join("tests")
        .join("fixtures")
        .join("kb")
}

fn listed(root: &Path) -> Output {
    fire()
        .args(["brain", "list", "--json", "--kb-source"])
        .arg(kb_fixture())
        .arg("--state-dir")
        .arg(root)
        .output()
        .unwrap()
}

#[test]
fn brain_list_shows_the_knowledge_bases_brains() {
    let root = tempfile::tempdir().unwrap();
    let output = listed(root.path());
    assert_eq!(code(&output), 0);
    let document = json(&output);
    let brains = document["brains"].as_array().unwrap();
    assert_eq!(brains.len(), 2);
    assert_eq!(brains[0]["id"], "brain.ever-api");
    assert_eq!(brains[0]["licence"], "Ever API service terms");
    assert_eq!(brains[0]["minimum"], "network.online is true");
    assert_eq!(brains[0]["evaluated"], false);
    assert_eq!(brains[1]["id"], "brain.own-key");
}

#[test]
fn brain_list_distinguishes_a_record_from_a_passing_grade() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("kb");
    for file in [
        "brains/catalogue.json",
        "prompts/plan.json",
        "providers/capabilities.json",
    ] {
        let destination = source.join(file);
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::copy(kb_fixture().join(file), destination).unwrap();
    }
    let path = source.join("brains/catalogue.json");
    let mut catalogue: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    catalogue["brains"][0]["eval"]["result"] = Value::from("brains/eval/1/ever-api.json");
    fs::write(path, serde_json::to_vec(&catalogue).unwrap()).unwrap();

    let mut command = fire();
    command
        .args(["brain", "list", "--kb-source"])
        .arg(&source)
        .arg("--state-dir")
        .arg(root.path().join("state"));
    let output = command.output().unwrap();
    assert_eq!(code(&output), 0);
    let text = stdout(&output);
    assert!(
        text.contains("checked:  evaluation record listed"),
        "{text}"
    );
    assert!(text.contains("no evaluation record listed"), "{text}");
    assert!(!text.contains("passed"), "{text}");

    let output = command.arg("--json").output().unwrap();
    assert_eq!(code(&output), 0);
    let document = json(&output);
    assert_eq!(document["brains"][0]["evaluated"], true);
    assert_eq!(document["brains"][1]["evaluated"], false);
}

#[test]
fn brain_list_without_a_knowledge_base_says_so() {
    let root = tempfile::tempdir().unwrap();
    let output = run(&["brain", "list", "--json"], root.path());
    // 20, and not a code of this command's own: the knowledge-base client already names every
    // way its store can be unusable, and one name means one number (F03 §3.6). Nothing has been
    // synced here, which is `kb_not_synced` and not `kb_unavailable` — that one means a release
    // was looked for and could not be fetched, which is a different thing to tell a user.
    assert_eq!(code(&output), 20);
    assert_eq!(json(&output)["error"]["code"], "kb_not_synced");
}

#[test]
fn brain_test_with_no_model_passes_with_no_network_and_no_state_root() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("never-created");
    let output = run(&["brain", "test", "--brain", "none", "--json"], &root);
    assert_eq!(code(&output), 0);
    let document = json(&output);
    assert_eq!(document["passed"], true);
    assert_eq!(document["brain"]["kind"], "none");
    assert_eq!(document["brain"]["data_leaves_machine"], false);
    assert_eq!(document["action"]["action"], "propose_slot");
    assert!(!root.exists(), "a check creates nothing");
}

#[test]
fn brain_test_can_show_what_was_sent() {
    let root = tempfile::tempdir().unwrap();
    let output = run(
        &["brain", "test", "--brain", "none", "--show-sent", "--json"],
        root.path(),
    );
    assert_eq!(code(&output), 0);
    let document = json(&output);
    assert_eq!(document["sent"]["leaves_machine"], false);
    assert_eq!(document["sent"]["blocks"].as_array().unwrap().len(), 1);
}

#[test]
fn a_malformed_action_is_refused_and_changes_nothing() {
    let root = tempfile::tempdir().unwrap();
    for (answer, wanted) in [
        (
            r#"{"action":"install","what":"everything"}"#,
            "unknown_action",
        ),
        (
            r#"{"action":"pick_config","service":"svc","config":"stop"}"#,
            "action_not_allowed",
        ),
        (
            r#"{"action":"propose_slot","slot":"check","candidate":"check.invented","why":"x"}"#,
            "unknown_value",
        ),
        (r#"{"action":"note"}"#, "missing_field"),
    ] {
        let output = run(
            &["brain", "test", "--answer", answer, "--json"],
            root.path(),
        );
        assert_eq!(code(&output), 31, "{answer}");
        let document = json(&output);
        assert_eq!(document["error"]["code"], "brain_invalid_output");
        let message = document["error"]["message"].as_str().unwrap();
        assert!(message.contains(wanted), "{message}");
        assert!(message.contains("nothing changed"));
    }
    let entries: Vec<_> = fs::read_dir(root.path()).unwrap().collect();
    assert!(entries.is_empty(), "a refusal writes nothing at all");
}

#[test]
fn a_well_formed_answer_passes_the_same_check() {
    let root = tempfile::tempdir().unwrap();
    let answer =
        r#"{"action":"propose_slot","slot":"check","candidate":"check.second","why":"it fits"}"#;
    let output = run(
        &["brain", "test", "--answer", answer, "--json"],
        root.path(),
    );
    assert_eq!(code(&output), 0);
    assert_eq!(json(&output)["action"]["candidate"], "check.second");
}

#[test]
fn brain_set_stores_the_choice_and_list_shows_it() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(code(&run(&["state", "init"], root.path())), 0);
    // Spec F12 A-F12-50 (D-F12-96): before anyone chooses, nothing is selected, and the text
    // says Fire plans with no model until a brain is chosen.
    let before = json(&listed(root.path()));
    assert!(before.get("selected").is_none(), "{before}");
    let text = fire()
        .args(["brain", "list", "--kb-source"])
        .arg(kb_fixture())
        .arg("--state-dir")
        .arg(root.path())
        .output()
        .unwrap();
    assert!(
        stdout(&text).contains("chosen:         nothing yet"),
        "{}",
        stdout(&text)
    );

    let output = run(&["brain", "set", "none", "--json"], root.path());
    assert_eq!(code(&output), 0);
    assert_eq!(json(&output)["brain"]["kind"], "none");

    assert_eq!(json(&listed(root.path()))["selected"]["kind"], "none");

    let config: Value =
        serde_json::from_slice(&fs::read(root.path().join("config.json")).unwrap()).unwrap();
    assert_eq!(config["listen"], "127.0.0.1:3473");
    assert_eq!(config["brain"]["kind"], "none");
}

#[test]
fn brain_set_never_stores_a_key() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(code(&run(&["state", "init"], root.path())), 0);
    let output = run(
        &[
            "brain",
            "set",
            "byok",
            "--provider",
            "provider.one",
            "--model",
            "a-model",
            "--base-url",
            "https://example.invalid/v1",
            "--json",
        ],
        root.path(),
    );
    assert_eq!(code(&output), 0);
    assert_eq!(json(&output)["brain"]["key_ref"], "brain.key.one");
    let written = String::from_utf8(fs::read(root.path().join("config.json")).unwrap()).unwrap();
    assert!(written.contains("key_ref"));
    assert!(!written.contains("sk-"));
}

/// Whether any file under `folder` but the secret store holds `text`.
fn held_outside_the_secret_store(folder: &Path, text: &str) -> bool {
    fs::read_dir(folder)
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| {
            let path = entry.path();
            if path.is_dir() {
                held_outside_the_secret_store(&path, text)
            } else {
                path.file_name().is_some_and(|name| name != "secrets.json")
                    && fs::read(&path)
                        .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(text))
            }
        })
}

/// Spec F19, D-F19-21 (A-F19-16): a key a controller hands over in a file goes into the secret
/// store, under the name the selection holds; the settings hold the name and never the key, the
/// file is left as it is, and `http` is accepted only to the loopback address.
#[test]
fn brain_set_byok_takes_a_key_from_a_file_into_the_secret_store() {
    const KEY: &str = "controller-key-0d7f3b";
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    assert_eq!(code(&run(&["state", "init"], root.path())), 0);
    let key_file = outside.path().join("brain.key");
    fs::write(&key_file, format!("{KEY}\n")).unwrap();
    let set = |base_url: &str| {
        run(
            &[
                "brain",
                "set",
                "byok",
                "--model",
                "a-model",
                "--base-url",
                base_url,
                "--key-file",
                key_file.to_str().unwrap(),
                "--json",
            ],
            root.path(),
        )
    };

    let output = set("http://127.0.0.1:18080/v1");
    assert_eq!(code(&output), 0, "{}", stdout(&output));
    assert_eq!(json(&output)["brain"]["key_ref"], "brain.key.compatible");
    assert!(!stdout(&output).contains(KEY));
    let secrets = fs::read_to_string(root.path().join("secrets.json")).unwrap();
    assert!(secrets.contains(KEY), "the key is in the secret store");
    assert!(
        !held_outside_the_secret_store(root.path(), KEY),
        "the key is in a file Fire wrote that is not the secret store"
    );
    assert_eq!(fs::read_to_string(&key_file).unwrap(), format!("{KEY}\n"));
    let config: Value =
        serde_json::from_slice(&fs::read(root.path().join("config.json")).unwrap()).unwrap();
    assert_eq!(config["brain"]["base_url"], "http://127.0.0.1:18080/v1");
    assert_eq!(config["brain"]["key_ref"], "brain.key.compatible");

    // `http` elsewhere, and a scheme that is neither, are refused before anything is written.
    for refused in [
        "http://10.0.0.5:8000/v1",
        "http://example.invalid/v1",
        "http://127.0.0.1@example.invalid/v1",
        "ftp://127.0.0.1/v1",
    ] {
        let output = set(refused);
        assert_eq!(code(&output), 2, "{refused}: {}", stdout(&output));
    }
    for accepted in [
        "https://example.invalid/v1",
        "http://[::1]:9/v1",
        "http://localhost:9/v1",
    ] {
        assert_eq!(code(&set(accepted)), 0, "{accepted}");
    }
    // A key file for another kind of brain is a usage error.
    let other = run(
        &[
            "brain",
            "set",
            "none",
            "--key-file",
            key_file.to_str().unwrap(),
        ],
        root.path(),
    );
    assert_eq!(code(&other), 2);
}

#[test]
fn a_brain_that_needs_a_sign_in_says_so_before_it_needs_a_network() {
    let root = tempfile::tempdir().unwrap();
    let output = run(&["brain", "test", "--brain", "ever", "--json"], root.path());
    assert_eq!(code(&output), 33);
    assert_eq!(json(&output)["error"]["code"], "brain_auth");
}

#[test]
fn auth_status_reports_without_a_state_root_and_holds_no_token() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("never-created");
    let output = run(&["auth", "status", "--json"], &root);
    assert_eq!(code(&output), 0);
    let document = json(&output);
    assert_eq!(document["signed_in"], false);
    assert_eq!(document["device_key"], false);
    assert!(document["issuer"].as_str().unwrap().starts_with("https://"));
    assert!(!stdout(&output).contains("Bearer"));
}

#[test]
fn auth_status_names_the_provider_its_issuer_and_its_client() {
    let root = tempfile::tempdir().unwrap();
    // Nothing set: Ever ID, with the client the build carries for it.
    let document = json(&run(&["auth", "status", "--json"], root.path()));
    assert_eq!(document["provider"], "ever-id");
    assert_eq!(document["issuer"], "https://auth.ever.co");
    assert_eq!(
        document["client_id"],
        Value::from(fire_auth::EVER_ID_CLIENT_ID)
    );
    assert_eq!(document["other_session"], Value::Null);

    let output = run(&["auth", "status"], root.path());
    assert_eq!(code(&output), 0);
    let text = stdout(&output);
    assert!(text.contains("provider:   Ever ID (ever-id)"), "{text}");

    // An issuer the build has no client for says how to name one.
    let output = run_with(
        &["auth", "status"],
        root.path(),
        &[("FIRE_AUTH_ISSUER", NOWHERE)],
    );
    let text = stdout(&output);
    assert!(text.contains("FIRE_AUTH_CLIENT_ID"), "{text}");

    // Rauthy: Ever ID's issuer by default, its own client.
    let document = json(&run_with(
        &["auth", "status", "--json"],
        root.path(),
        RAUTHY,
    ));
    assert_eq!(document["provider"], "rauthy");
    assert_eq!(document["issuer"], "https://auth.ever.co");
    assert_eq!(document["client_id"], "ever-fire");

    // Each part can be overridden.
    let document = json(&run_with(
        &["auth", "status", "--json"],
        root.path(),
        &[
            ("FIRE_AUTH_ISSUER", "https://auth-stage.ever.co"),
            ("FIRE_AUTH_CLIENT_ID", "312345678901234567"),
        ],
    ));
    assert_eq!(document["provider"], "ever-id");
    assert_eq!(document["issuer"], "https://auth-stage.ever.co");
    assert_eq!(document["client_id"], "312345678901234567");
}

#[test]
fn an_unknown_provider_is_a_usage_error_for_every_auth_command() {
    let root = tempfile::tempdir().unwrap();
    let unknown = &[("FIRE_AUTH_PROVIDER", "retired")];
    for args in [
        &["auth", "status", "--json"][..],
        &["auth", "login", "--json"],
        &["auth", "logout", "--json"],
    ] {
        let output = run_with(args, root.path(), unknown);
        assert_eq!(code(&output), 2, "{args:?}");
        let message = json(&output)["error"]["message"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(message.contains("FIRE_AUTH_PROVIDER"), "{message}");
        assert!(message.contains("`ever-id` or `rauthy`"), "{message}");
    }
}

#[test]
fn auth_login_at_an_issuer_without_a_client_says_how_to_go_on() {
    let root = tempfile::tempdir().unwrap();
    for args in [
        &["auth", "login", "--json"][..],
        &["auth", "login", "--browser", "--json"],
    ] {
        let output = run_with(args, root.path(), &[("FIRE_AUTH_ISSUER", NOWHERE)]);
        assert_eq!(code(&output), 2, "{args:?}");
        let document = json(&output);
        assert_eq!(document["error"]["code"], "usage");
        let message = document["error"]["message"].as_str().unwrap();
        assert!(message.contains("Ever ID has no client"), "{message}");
        assert!(message.contains("FIRE_AUTH_CLIENT_ID="), "{message}");
        assert!(message.contains("FIRE_AUTH_PROVIDER=rauthy"), "{message}");
    }
}

#[test]
fn auth_login_stops_cleanly_when_the_issuer_does_not_answer() {
    let root = tempfile::tempdir().unwrap();
    for (args, env) in [
        (
            &["auth", "login", "--json"][..],
            &[
                ("FIRE_AUTH_ISSUER", NOWHERE),
                ("FIRE_AUTH_CLIENT_ID", "312345678901234567"),
            ][..],
        ),
        (
            &["auth", "login", "--browser", "--json"],
            &[
                ("FIRE_AUTH_PROVIDER", "rauthy"),
                ("FIRE_AUTH_ISSUER", NOWHERE),
            ],
        ),
    ] {
        let output = run_with(args, root.path(), env);
        assert_eq!(code(&output), 30, "{args:?}");
        let message = json(&output)["error"]["message"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(message.contains("could not be reached"), "{message}");
        assert!(
            !root.path().join("config.json").exists(),
            "nothing is kept from a sign-in that did not happen"
        );
    }
}

#[test]
fn auth_logout_on_a_machine_that_is_not_signed_in_succeeds() {
    let root = tempfile::tempdir().unwrap();
    let output = run(&["auth", "logout", "--json"], root.path());
    assert_eq!(code(&output), 0);
    assert_eq!(json(&output)["signed_out"], true);

    assert_eq!(code(&run(&["state", "init"], root.path())), 0);
    let output = run(&["auth", "logout", "--json"], root.path());
    assert_eq!(code(&output), 0);
    assert_eq!(json(&output)["signed_out"], true);
}

#[test]
fn the_outlines_names_still_work() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(code(&run(&["auth", "signout", "--json"], root.path())), 0);
    let nowhere = &[
        ("FIRE_AUTH_PROVIDER", "rauthy"),
        ("FIRE_AUTH_ISSUER", NOWHERE),
    ];
    assert_eq!(
        code(&run_with(
            &["auth", "signin", "--json"],
            root.path(),
            nowhere
        )),
        30
    );
    assert_eq!(
        code(&run_with(
            &["auth", "signin", "--json"],
            root.path(),
            &[("FIRE_AUTH_ISSUER", NOWHERE)]
        )),
        2
    );
}

/// A knowledge base in the compiled shape, written into `folder`, with one brain any machine can
/// run and one no machine can.
fn kb_with_an_impossible_brain(folder: &Path) {
    let brain = |id: &str, title: &str, minimum: Value| {
        serde_json::json!({
            "id": id,
            "title": title,
            "kind": "local",
            "licence": { "spdx": "Apache-2.0", "commercial": "yes", "restricted": "none" },
            "minimum": minimum,
        })
    };
    let index = serde_json::json!({
        "schema": "ever-fire/kb@1",
        "index": "brains",
        "items": [
            // One logical core is something every machine that can run this test has.
            brain("brain.modest", "A modest brain", serde_json::json!({
                "fact": "cpu.cores.logical", "gte": 1
            })),
            // A mebibyte short of sixteen exbibytes of memory is something none has, and it sits
            // beside a term the machine does meet, so the whole minimum has to fail on one "no".
            brain("brain.impossible", "An impossible brain", serde_json::json!({
                "all": [
                    { "fact": "cpu.cores.logical", "gte": 1 },
                    { "fact": "memory.total_bytes", "gte": 9_007_199_254_740_991_u64 }
                ]
            })),
        ],
    });
    fs::write(folder.join("brains.json"), index.to_string()).unwrap();
}

#[test]
fn a_machine_below_a_brains_minimum_is_told_so_and_shown_what_remains() {
    let root = tempfile::tempdir().unwrap();
    let kb = tempfile::tempdir().unwrap();
    kb_with_an_impossible_brain(kb.path());

    let output = fire()
        .args(["brain", "list", "--json", "--kb-source"])
        .arg(kb.path())
        .arg("--state-dir")
        .arg(root.path())
        .output()
        .unwrap();
    assert_eq!(code(&output), 0, "{}", stdout(&output));
    let document = json(&output);

    // The minimums are judged from this machine's own facts, not left as "not checked yet".
    let brains = document["brains"].as_array().unwrap();
    let verdict = |id: &str| {
        brains
            .iter()
            .find(|brain| brain["id"] == id)
            .unwrap_or_else(|| panic!("{id} is listed"))["meets_minimum"]
            .clone()
    };
    assert_eq!(verdict("brain.modest"), Value::Bool(true));
    assert_eq!(verdict("brain.impossible"), Value::Bool(false));
    assert_eq!(
        document["below_minimum"],
        serde_json::json!(["brain.impossible"])
    );

    // And a person reading the terminal is told which one is out and which is left.
    let output = fire()
        .args(["brain", "list", "--kb-source"])
        .arg(kb.path())
        .arg("--state-dir")
        .arg(root.path())
        .output()
        .unwrap();
    let text = stdout(&output);
    assert!(
        text.contains("this machine is below what these need: brain.impossible"),
        "{text}"
    );
    assert!(
        text.contains("the ones that remain: brain.modest"),
        "{text}"
    );
}

#[test]
fn a_machine_that_meets_every_minimum_is_not_told_it_is_below_any() {
    let root = tempfile::tempdir().unwrap();
    let output = listed(root.path());
    assert_eq!(code(&output), 0);
    // Absent, not an empty list: the field appears only when it has something to say.
    assert!(json(&output).get("below_minimum").is_none());
}
