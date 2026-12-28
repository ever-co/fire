// SPDX-License-Identifier: Apache-2.0
//! `fire plan` against a temporary state root (spec F09, A-F09-21 and A-F09-22).
//!
//! The bundle is built with `fire-kb`'s own builder, as the other command-line tests do, so these
//! tests prove the command and not the planning: its exit codes, its one JSON document, and that
//! nothing but the run's own folder appears. That bundle's catalog holds no model, so every plan
//! here is an incomplete one — which is the outcome that most needs proving at this level: it is
//! printed in full and it is not a success. What a plan *is* over a real release is the gate's to
//! prove, in `fire-eval`.
//!
//! The runs pass `--fast`, so that a test does not spend ten seconds measuring this machine.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use fire_kb::test_support::{BundleBuilder, write_with_tier};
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

/// A JSON text with the whitespace between its tokens removed, and nothing else touched:
/// strings and numbers stay character for character.
fn on_one_line(pretty: &str) -> String {
    let mut out = String::with_capacity(pretty.len());
    let (mut in_string, mut escaped) = (false, false);
    for character in pretty.chars() {
        if in_string {
            out.push(character);
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
        } else if character == '"' {
            in_string = true;
            out.push(character);
        } else if !character.is_whitespace() {
            out.push(character);
        }
    }
    out
}

/// Every file under a folder, relative to it.
fn files(root: &Path) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    if !root.is_dir() {
        return found;
    }
    let mut queue = vec![root.to_path_buf()];
    while let Some(folder) = queue.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                queue.push(path);
            } else {
                found.insert(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    found
}

/// A state root with a release synced into it.
struct Synced {
    _work: tempfile::TempDir,
    root: PathBuf,
}

fn synced() -> Synced {
    let work = tempfile::tempdir().unwrap();
    let root = work.path().join("state");
    let bundle = work.path().join("bundle");
    let keys = work.path().join("keys");
    // In date by the real clock: the binary judges the release against today.
    BundleBuilder::in_date().build().write_to(&bundle).unwrap();
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::write(
        keys.join("dev-local.pub"),
        fire_kb::test_support::TestKey::from_seed(11).public_file(),
    )
    .unwrap();
    assert_eq!(code(&run(&["state", "init"], &root)), 0);
    let sync = fire()
        .args(["kb", "sync", "--channel", "edge", "--kb-source"])
        .arg(&bundle)
        .arg("--kb-keys")
        .arg(&keys)
        .arg("--state-dir")
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(code(&sync), 0, "{}", String::from_utf8_lossy(&sync.stderr));
    Synced { _work: work, root }
}

#[test]
fn without_a_state_root_it_exits_3_and_writes_nothing() {
    let work = tempfile::tempdir().unwrap();
    let root = work.path().join("state");
    let output = run(&["plan", "--intent", "balanced", "--fast", "--json"], &root);
    assert_eq!(code(&output), 3);
    assert_eq!(json(&output)["error"]["code"], "state_not_initialised");
    assert!(!root.exists(), "the state root was created");
}

#[test]
fn without_a_synced_release_it_exits_20_and_writes_nothing() {
    let work = tempfile::tempdir().unwrap();
    let root = work.path().join("state");
    assert_eq!(code(&run(&["state", "init"], &root)), 0);
    let before = files(&root);
    let output = run(&["plan", "--intent", "balanced", "--fast", "--json"], &root);
    assert_eq!(code(&output), 20);
    assert_eq!(json(&output)["error"]["code"], "kb_not_synced");
    assert_eq!(files(&root), before, "something was written");
}

#[test]
fn it_needs_an_intent_and_takes_only_the_five() {
    let work = tempfile::tempdir().unwrap();
    let root = work.path().join("state");
    assert_eq!(code(&run(&["plan"], &root)), 2);
    assert_eq!(code(&run(&["plan", "--intent", "quickest"], &root)), 2);
}

#[test]
fn it_prints_one_plan_document_and_only_the_runs_folder_appears() {
    let fixture = synced();
    let before = files(&fixture.root);

    let output = run(
        &[
            "plan", "--intent", "balanced", "--brain", "none", "--fast", "--json",
        ],
        &fixture.root,
    );
    // The catalog of this bundle is empty, so nothing meets the intent: the plan is printed and
    // the exit code says it is incomplete.
    assert_eq!(
        code(&output),
        10,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let document = json(&output);
    assert_eq!(document["outcome"], "plan_incomplete");
    assert!(
        document["explanation"][0]
            .as_str()
            .unwrap()
            .starts_with("Nothing meets the intent `balanced` for the text slot"),
        "{}",
        document["explanation"]
    );
    assert_eq!(document["slots"][0]["undecided"]["cause"], "no_candidates");
    assert_eq!(document["stage"], "REVIEW");
    assert_eq!(document["intent"], "balanced");
    assert_eq!(document["brain"]["kind"], "none");
    assert_eq!(document["brain"]["leaves_machine"], false);
    assert_eq!(document["slots"][0]["slot"], "text");
    assert!(
        document["plan"]["approval"].is_null(),
        "nothing can approve a plan yet"
    );
    assert!(
        document["plan"]["plan_id"]
            .as_str()
            .unwrap()
            .starts_with("pln_")
    );

    // Nothing but the run's own four files appeared, and nothing that was there is gone.
    let folder = format!("runs/{}", document["run_id"].as_str().unwrap());
    assert!(folder.starts_with("runs/run_"), "{folder}");
    let after = files(&fixture.root);
    let new: Vec<&String> = after.difference(&before).collect();
    assert_eq!(
        new,
        [
            &format!("{folder}/journal.jsonl"),
            &format!("{folder}/plan.json"),
            &format!("{folder}/review.json"),
            &format!("{folder}/run.json"),
        ]
    );
    assert!(before.is_subset(&after));
    // What the command printed is the review in the run's folder: the same document, on one
    // line as every command prints JSON. A view that reads the folder shows this document and
    // no other (D-F09-37). The two are compared as text, with the file's layout taken out and
    // nothing parsed, because a parsed number can change in its last digit.
    let on_disk = std::fs::read_to_string(fixture.root.join(&folder).join("review.json")).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("{}\n", on_one_line(&on_disk)),
        "the printed document is not the run's review file"
    );
}

#[test]
fn the_text_form_says_what_was_and_was_not_done() {
    let fixture = synced();
    let output = run(
        &["plan", "--intent", "smartest", "--brain", "none", "--fast"],
        &fixture.root,
    );
    assert_eq!(code(&output), 10);
    let text = stdout(&output);
    assert!(text.contains("intent smartest"), "{text}");
    assert!(
        text.contains("Nothing meets the intent `smartest` for the text slot on this machine."),
        "{text}"
    );
    assert!(text.contains("brain:          none"), "{text}");
    assert!(text.contains("downloads:"), "{text}");
    assert!(text.contains("steps:"), "{text}");
    assert!(
        text.contains("Nothing was downloaded, installed or started"),
        "{text}"
    );
}

#[test]
fn a_model_the_catalog_does_not_hold_is_a_usage_error() {
    let fixture = synced();
    let before = files(&fixture.root);
    let output = run(
        &[
            "plan",
            "--intent",
            "balanced",
            "--brain",
            "none",
            "--model",
            "model.not-in-the-catalog",
            "--fast",
            "--json",
        ],
        &fixture.root,
    );
    assert_eq!(code(&output), 2);
    assert_eq!(json(&output)["error"]["code"], "usage");
    assert_eq!(files(&fixture.root), before, "a run was started for it");
}

/// Spec F09 D-F09-110, F15 A-F15-19: `--device` pins the plan to a device of the machine by
/// its stable id and is kept with the run; an id the machine does not have is a usage error
/// that names the ones it has, before a run exists; and a setup that is carried on keeps the
/// device it started with, so `--resume` takes none.
#[test]
fn a_device_is_pinned_and_kept_with_the_run_or_refused_before_a_run_exists() {
    let fixture = synced();
    let profile = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../fire-eval/fixtures/eval/profiles/server-two-24gb-cards.json");
    let plan = |device: &str, json: bool| {
        let mut args = vec![
            "plan",
            "--intent",
            "balanced",
            "--brain",
            "none",
            "--device",
            device,
            "--profile",
            profile.to_str().unwrap(),
        ];
        if json {
            args.push("--json");
        }
        run(&args, &fixture.root)
    };
    let before = files(&fixture.root);
    let unknown = plan("gpu:pci:0000:99:00.0", true);
    assert_eq!(code(&unknown), 2);
    let error = &json(&unknown)["error"];
    assert_eq!(error["code"], "usage");
    let said = error["message"].as_str().unwrap();
    for id in ["gpu:pci:0000:41:00.0", "gpu:pci:0000:c1:00.0", "cpu"] {
        assert!(said.contains(id), "{said}");
    }
    assert_eq!(files(&fixture.root), before, "a run was started for it");

    // The processor is a device of every machine.
    let processor = plan("cpu", false);
    assert!(matches!(code(&processor), 0 | 10), "{}", stdout(&processor));
    assert!(
        stdout(&processor).starts_with("device:         cpu, as --device asked"),
        "{}",
        stdout(&processor)
    );
    let runs: Vec<PathBuf> = std::fs::read_dir(fixture.root.join("runs"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(runs.len(), 1);
    let record: Value =
        serde_json::from_slice(&std::fs::read(runs[0].join("run.json")).unwrap()).unwrap();
    assert_eq!(record["constraints"]["device"], "cpu", "{record}");

    let resumed = run(
        &[
            "setup",
            "--resume",
            "run_01JD3W5N8Q0000000000000002",
            "--device",
            "cpu",
        ],
        &fixture.root,
    );
    assert_eq!(code(&resumed), 2);
}

#[test]
fn a_brain_that_cannot_be_opened_does_not_stop_the_plan() {
    let fixture = synced();
    // A local brain with no server running: nothing is started for it, and the plan is made
    // from the knowledge base's defaults and says so.
    let output = run(
        &[
            "plan", "--intent", "balanced", "--brain", "local", "--fast", "--json",
        ],
        &fixture.root,
    );
    assert_eq!(code(&output), 10);
    let document = json(&output);
    assert_eq!(document["brain"]["kind"], "local");
    assert_eq!(document["brain"]["replaced"], "brain_unavailable");
    assert!(
        document["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note["code"] == "brain_replaced")
    );
}

// ── a plan of actions, over the release that has the first path's recipes ────

/// A state root with the first path's release synced into it, and a recorded machine's
/// profile in a file beside it.
struct FirstPath {
    _temp: tempfile::TempDir,
    root: PathBuf,
    profile: PathBuf,
}

fn first_path(machine: &str) -> FirstPath {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let release = fire_eval::fixtures::release_dir(fire_eval::fixtures::RELEASE);
    fire_eval::fixtures::sync_release(&release, &root).unwrap();
    let recorded = fire_eval::fixtures::machines(&fire_eval::fixtures::eval_dir())
        .unwrap()
        .into_iter()
        .find(|found| found.name == machine)
        .unwrap_or_else(|| panic!("the harness carries no machine named `{machine}`"));
    let profile = temp.path().join("profile.json");
    std::fs::write(
        &profile,
        serde_json::to_string_pretty(&recorded.profile).unwrap(),
    )
    .unwrap();
    FirstPath {
        _temp: temp,
        root,
        profile,
    }
}

fn plan(fixture: &FirstPath, more: &[&str]) -> Output {
    fire()
        .args([
            "plan",
            "--intent",
            "balanced",
            "--brain",
            "none",
            "--profile",
        ])
        .arg(&fixture.profile)
        .args(more)
        .arg("--state-dir")
        .arg(&fixture.root)
        .output()
        .unwrap()
}

#[test]
fn the_first_path_plans_thirteen_actions_and_records_their_digest() {
    // A machine the engine of this release has a variant of its recipes for.
    let fixture = first_path("desktop-16gb");
    let before = files(&fixture.root);
    let output = plan(&fixture, &["--json"]);
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let document = json(&output);
    assert_eq!(document["outcome"], "planned");

    // Thirteen actions, numbered through, in the order they would run: the engine's install,
    // the model into the store, serve, verify.
    let actions = document["actions"]
        .as_array()
        .expect("the review lists actions");
    assert_eq!(actions.len(), 13);
    let numbers: Vec<u64> = actions
        .iter()
        .map(|action| action["n"].as_u64().unwrap())
        .collect();
    assert_eq!(numbers, (1..=13).collect::<Vec<u64>>());
    let engine = document["plan"]["slots"][0]["engine"].as_str().unwrap();
    let mut recipes: Vec<&str> = actions
        .iter()
        .map(|action| action["step"]["recipe"].as_str().unwrap())
        .collect();
    recipes.dedup();
    assert_eq!(
        recipes,
        [
            format!("{engine}/install").as_str(),
            "store/model",
            format!("{engine}/serve").as_str(),
            format!("{engine}/verify").as_str()
        ]
    );
    // Each says its kind, its class and how it is undone; the first is a download, and says
    // of what and how large.
    for action in actions {
        assert!(action["kind"].is_string(), "{action}");
        assert!(action["safety"].is_string(), "{action}");
        assert!(action["undo"].is_string(), "{action}");
    }
    assert_eq!(actions[0]["kind"], "fetch");
    assert!(actions[0]["downloads"][0]["bytes"].as_u64().unwrap() > 0);
    assert!(actions[0]["downloads"][0]["artifact"].is_string());
    // The steps are the four the actions come from, and the variant the slot names is the
    // install step's.
    let steps = document["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 4);
    assert_eq!(document["plan"]["slots"][0]["variant"], steps[0]["variant"]);
    assert!(steps[0]["variant"].is_string());
    // A download row carries what the consent check reads.
    assert_ne!(document["downloads"].as_array().unwrap().len(), 0);

    // The digest of that list is in the plan, and in `plan.json`.
    let digest = document["plan"]["actions_sha256"]
        .as_str()
        .expect("the plan records a digest");
    assert_eq!(digest.len(), 64);
    assert!(digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let folder = format!("runs/{}", document["run_id"].as_str().unwrap());
    let stored: Value = serde_json::from_str(
        &std::fs::read_to_string(fixture.root.join(&folder).join("plan.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(stored["actions_sha256"], digest);
    assert!(stored["approval"].is_null(), "a plan approves nothing");

    // The files a plan adds are exactly the run's own four.
    let after = files(&fixture.root);
    let new: Vec<&String> = after.difference(&before).collect();
    assert_eq!(
        new,
        [
            &format!("{folder}/journal.jsonl"),
            &format!("{folder}/plan.json"),
            &format!("{folder}/review.json"),
            &format!("{folder}/run.json"),
        ]
    );
    assert!(before.is_subset(&after));
    // And what was printed is the run's review file, byte for byte but for its layout.
    let on_disk = std::fs::read_to_string(fixture.root.join(&folder).join("review.json")).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("{}\n", on_one_line(&on_disk))
    );

    // The text form prints the same list, one line per action, and the same digest: a second
    // plan for the same machine over the same release resolves to the same actions.
    let output = plan(&fixture, &[]);
    assert_eq!(code(&output), 0);
    let text = stdout(&output);
    let listed: Vec<&str> = text
        .lines()
        .skip_while(|line| *line != "actions:")
        .skip(1)
        .take_while(|line| line.starts_with("  "))
        .collect();
    assert_eq!(listed.len(), 13, "{text}");
    for (line, n) in listed.iter().zip(1..) {
        assert!(line.starts_with(&format!("  {n}. ")), "{line}");
        assert!(line.contains(" · class S"), "{line}");
        assert!(line.contains(" · undo: "), "{line}");
    }
    assert!(listed[0].contains("fetch "), "{}", listed[0]);
    assert!(
        text.contains(&format!("actions digest: sha256 {digest}")),
        "{text}"
    );
}

#[test]
fn another_platform_has_no_variant_and_says_so() {
    // A machine of another system: the engine's recipes have no variant for it.
    let fixture = first_path("linux-nvidia-server");
    let output = plan(&fixture, &["--json"]);
    assert_eq!(
        code(&output),
        10,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let document = json(&output);
    assert_eq!(document["outcome"], "plan_incomplete");
    // No action and no digest: absent, not an empty list.
    assert!(document.get("actions").is_none(), "{}", document["actions"]);
    assert!(document["plan"].get("actions_sha256").is_none());
    // Every choice was refused by a recipe, and each says which code.
    let slot = &document["slots"][0];
    assert!(slot["undecided"].is_object());
    let refused = slot["refused"].as_array().unwrap();
    assert_ne!(refused.len(), 0);
    for choice in refused {
        assert_eq!(choice["violation"], "recipe_refused");
        assert!(
            choice["detail"].as_str().unwrap().contains("VARIANT_NONE"),
            "{choice}"
        );
    }
    assert!(
        document["explanation"][0]
            .as_str()
            .unwrap()
            .contains("VARIANT_NONE"),
        "{}",
        document["explanation"]
    );
    // The ranking is unchanged and still shown: the candidates are there to read.
    assert_ne!(slot["others"].as_array().unwrap().len(), 0);

    let output = plan(&fixture, &[]);
    assert_eq!(code(&output), 10);
    let text = stdout(&output);
    assert!(text.contains("VARIANT_NONE"), "{text}");
    assert!(text.contains("actions:\n  none listed: "), "{text}");
    assert!(!text.contains("actions digest"), "{text}");
}

/// A-F15-16: a workload the release does not define is refused before a run exists, and the
/// sentence says what the release defines; a setup that is carried on keeps its own.
#[test]
fn a_workload_the_release_does_not_define_is_a_usage_error() {
    let fixture = synced();
    let before = files(&fixture.root);
    let output = run(
        &[
            "plan",
            "--intent",
            "smartest",
            "--brain",
            "none",
            "--workload",
            "coding",
            "--fast",
            "--json",
        ],
        &fixture.root,
    );
    assert_eq!(code(&output), 2);
    let refusal = json(&output);
    assert_eq!(refusal["error"]["code"], "usage");
    assert!(
        refusal["error"]["message"]
            .as_str()
            .unwrap()
            .contains("defines no workloads"),
        "{refusal}"
    );
    assert_eq!(files(&fixture.root), before, "a run was started for it");

    let carried = run(
        &[
            "setup",
            "--resume",
            "run_01M7GYZ7AFAGKVVSMSWYWWDKTD",
            "--workload",
            "chat",
        ],
        &fixture.root,
    );
    assert_eq!(
        code(&carried),
        2,
        "--resume keeps the workload it started with"
    );
}

/// A line of the knowledge base's tier of model candidates, as its generator writes one.
fn candidate_line(repo: &str, base: Option<&str>, popularity: u8, digest: char) -> Value {
    let mut line = serde_json::json!({
        "repo": repo,
        "revision": "0123456789abcdef0123456789abcdef01234567",
        "slot": "text",
        "licence": { "tag": "apache-2.0", "spdx": "Apache-2.0", "class": "permissive",
                     "commercial": "yes", "restricted": "none" },
        "gated": false,
        "popularity": popularity,
        "builds": [{ "format": "gguf", "quant": "Q4_K_M", "file": "model-Q4_K_M.gguf",
                     "bytes": 4_000_000_000_u64, "sha256": digest.to_string().repeat(64) }],
        "params": 7_000_000_000_u64,
        "context": 8192
    });
    if let Some(base) = base {
        line["base"] = serde_json::json!(base);
    }
    line
}

/// A state root with a release that has a tier of model candidates, synced, and the tier
/// fetched beside it when `fetch` says so (`fire kb sync --candidates`).
fn synced_with_tier(fetch: bool) -> Synced {
    synced_with(
        vec![
            candidate_line("Maker/Seven-B-GGUF", Some("Origin/Seven-B"), 5, 'a'),
            candidate_line("Solo/Eight-B-GGUF", None, 4, 'c'),
        ],
        if fetch { &["--candidates"][..] } else { &[] },
    )
}

/// A state root with a release whose tier is `lines`, synced with these flags of `fire kb sync`.
fn synced_with(lines: Vec<Value>, flags: &[&str]) -> Synced {
    let work = tempfile::tempdir().unwrap();
    let root = work.path().join("state");
    let bundle = work.path().join("bundle");
    let keys = work.path().join("keys");
    // The bundle's engine serves the tier's one format, as the knowledge base's llama.cpp article
    // says of its own (`formats`, `recipes`): a candidate with no curated model to be like is
    // loaded by an engine that serves its format.
    let name = fire_types::kb::IndexName::Articles;
    let mut articles: Value =
        serde_json::from_slice(&fire_kb::test_support::sample_files()[&name.bundle_path()])
            .unwrap();
    for item in articles["items"].as_array_mut().unwrap() {
        if item["id"] == "engine.example" {
            item["meta"]["formats"] = serde_json::json!(["gguf"]);
            item["meta"]["recipes"] = serde_json::json!(["install", "serve"]);
        }
    }
    BundleBuilder::in_date()
        .with_index(name, &articles)
        .with_candidates(lines)
        .build()
        .write_to(&bundle)
        .unwrap();
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::write(
        keys.join("dev-local.pub"),
        fire_kb::test_support::TestKey::from_seed(11).public_file(),
    )
    .unwrap();
    assert_eq!(code(&run(&["state", "init"], &root)), 0);
    let mut sync = fire();
    sync.args(["kb", "sync", "--channel", "edge", "--kb-source"])
        .arg(&bundle)
        .arg("--kb-keys")
        .arg(&keys)
        .arg("--state-dir")
        .arg(&root);
    sync.args(flags);
    let sync = sync.output().unwrap();
    assert_eq!(code(&sync), 0, "{}", String::from_utf8_lossy(&sync.stderr));
    Synced { _work: work, root }
}

/// Spec F15 D-F15-61 (A-F15-36 in part): `fire models --untested` lists the tier from the disk,
/// each line as not yet tested with its licence; `--search` keeps the lines whose repository or
/// base holds every word; a tier not on this machine is named and nothing is fetched.
#[test]
fn the_tier_is_listed_by_its_words_each_line_not_yet_tested() {
    let fixture = synced_with_tier(true);
    let output = run(
        &["models", "--untested", "--search", "ORIGIN", "--json"],
        &fixture.root,
    );
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let document = json(&output);
    assert_eq!(document["matched"], 1, "{document}");
    assert_eq!(document["lines"][0]["repo"], "Maker/Seven-B-GGUF");
    assert_eq!(document["lines"][0]["licence"]["class"], "permissive");

    let output = run(&["models", "--untested", "--limit", "1"], &fixture.root);
    assert_eq!(code(&output), 0);
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        text.contains("not yet tested  Maker/Seven-B-GGUF"),
        "{text}"
    );
    assert!(
        !text.contains("Solo/Eight-B-GGUF"),
        "a limit of one lists one: {text}"
    );
    assert!(text.contains("by its uploader"), "{text}");

    // Neither a list nor an act: a usage error.
    assert_eq!(code(&run(&["models"], &fixture.root)), 2);
    assert_eq!(
        code(&run(&["models", "--search", "seven"], &fixture.root)),
        2
    );

    let fixture = synced_with_tier(false);
    let output = run(&["models", "--untested", "--json"], &fixture.root);
    assert_eq!(code(&output), 20);
    assert_eq!(json(&output)["error"]["reason"], "CANDIDATES_NOT_FETCHED");
}

fn plan_model(root: &Path, model: &str, more: &[&str]) -> Output {
    let mut args = vec![
        "plan", "--intent", "balanced", "--brain", "none", "--model", model, "--fast", "--json",
    ];
    args.extend_from_slice(more);
    run(&args, root)
}

/// Spec F09 D-F09-142, F15 D-F15-61 (A-F09-77 in part): `--model` takes a hub repository, or
/// the one a candidate says it was made from; the candidate is taken and planned, and the
/// review says on it that nobody here has run it. A plan that names no model holds none.
#[test]
fn a_model_named_by_its_repository_is_planned_from_the_tier_and_shown_as_not_yet_tested() {
    let fixture = synced_with_tier(true);

    // No model named: the tier is not in the plan at all.
    let output = run(
        &[
            "plan", "--intent", "balanced", "--brain", "none", "--fast", "--json",
        ],
        &fixture.root,
    );
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(!text.contains("\"untested\""), "{text}");
    assert!(!text.contains("NOT_YET_TESTED"), "{text}");

    // By the base it says it was made from, in another letter case.
    for name in [
        "Maker/Seven-B-GGUF",
        "origin/seven-b",
        "Maker/Seven-B-GGUF:q4_k_m",
    ] {
        let output = plan_model(&fixture.root, name, &[]);
        let document = json(&output);
        let slot = &document["slots"][0];
        let untested = [
            &slot["chosen"]["untested"],
            &slot["kept_out"][0]["untested"],
        ]
        .into_iter()
        .find(|untested| !untested.is_null())
        .unwrap_or_else(|| panic!("{name}: no candidate carries `untested`: {document}"));
        assert_eq!(untested["repo"], "Maker/Seven-B-GGUF", "{name}");
        assert_eq!(untested["file"], "model-Q4_K_M.gguf", "{name}");
        assert_eq!(untested["licence"]["tag"], "apache-2.0", "{name}");
        assert!(
            document["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|note| note["code"] == "NOT_YET_TESTED")
                || slot["chosen"].is_null(),
            "{name}: {document}"
        );
    }
    // What was taken is kept beside the release, once.
    let taken: Value = serde_json::from_slice(
        &std::fs::read(fixture.root.join("kb/candidates/taken.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(taken["taken"].as_array().unwrap().len(), 1, "{taken}");
    // And the status says so, on a line of its own.
    let status = stdout(&run(&["kb", "status"], &fixture.root));
    assert!(
        status
            .lines()
            .any(|line| line.starts_with("candidates:") && line.ends_with("; 1 named here")),
        "{status}"
    );
}

/// Spec F15 D-F15-61: a name in neither tier is a usage error before a run exists, a label no
/// build has is one too, and a release whose tier was not fetched says so with exit 20.
#[test]
fn a_name_in_neither_tier_is_refused_and_a_tier_not_fetched_is_named() {
    let fixture = synced_with_tier(true);
    let before = files(&fixture.root);
    for name in ["Nobody/Nothing-GGUF", "Maker/Seven-B-GGUF:Q2_K"] {
        let output = plan_model(&fixture.root, name, &[]);
        assert_eq!(code(&output), 2, "{name}");
        assert_eq!(json(&output)["error"]["code"], "usage", "{name}");
    }
    assert_eq!(
        files(&fixture.root),
        before,
        "a run was started for a name in neither tier"
    );

    let fixture = synced_with_tier(false);
    let output = plan_model(&fixture.root, "Maker/Seven-B-GGUF", &[]);
    assert_eq!(code(&output), 20);
    assert_eq!(json(&output)["error"]["reason"], "CANDIDATES_NOT_FETCHED");
}

/// Spec F09 D-F09-146, F15 D-F15-62 (A-F15-37 in part): `--model <slot>=<name>`. A word that
/// is no slot, a slot named twice, a slot the run does not plan, and a name for another slot
/// that is no model of the release are each a usage error before a run exists; the tier of
/// candidates is never asked for another slot's model.
#[test]
fn a_model_is_named_for_a_slot_and_held_to_it() {
    let fixture = synced();
    let before = files(&fixture.root);
    for args in [
        vec!["--model", "nothing=model.example"],
        vec![
            "--slots",
            "text,embeddings",
            "--model",
            "embeddings=model.a",
            "--model",
            "embeddings=model.b",
        ],
        vec!["--model", "embeddings=model.a"],
        vec![
            "--slots",
            "text,embeddings",
            "--model",
            "embeddings=Nobody/Nothing-GGUF",
        ],
    ] {
        let mut all = vec![
            "plan", "--intent", "balanced", "--brain", "none", "--fast", "--json",
        ];
        all.extend(args.iter().copied());
        let output = run(&all, &fixture.root);
        assert_eq!(
            code(&output),
            2,
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert_eq!(json(&output)["error"]["code"], "usage", "{args:?}");
    }
    assert_eq!(files(&fixture.root), before, "a run was started");
}

/// The knowledge base's published release, as the harness carries it.
fn published_release() -> PathBuf {
    fire_eval::fixtures::release_dir(fire_eval::fixtures::GATE_RELEASE)
}

/// The release in `release`, synced with its own clock, and a recorded 64 GB desktop's profile
/// beside it: three slots of catalogue models to plan.
fn on_a_desktop(release: &Path) -> FirstPath {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    fire_eval::fixtures::sync_release(release, &root).unwrap();
    let recorded = fire_eval::fixtures::machines(&fire_eval::fixtures::eval_dir())
        .unwrap()
        .into_iter()
        .find(|found| found.name == "desktop-64gb")
        .unwrap();
    let profile = temp.path().join("profile.json");
    std::fs::write(
        &profile,
        serde_json::to_string_pretty(&recorded.profile).unwrap(),
    )
    .unwrap();
    FirstPath {
        _temp: temp,
        root,
        profile,
    }
}

/// `fire plan --json` of text, embeddings and speech to text, with `--model` once per name.
fn plan_three_slots(fixture: &FirstPath, models: &[String]) -> Output {
    let mut args = vec![
        "--json".to_owned(),
        "--slots".to_owned(),
        "text,embeddings,stt".to_owned(),
    ];
    for model in models {
        args.extend(["--model".to_owned(), model.clone()]);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    plan(fixture, &args)
}

/// A slot's chosen model and who chose it.
fn chosen_in(document: &Value, slot: &str) -> (String, String) {
    let found = document["slots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|one| one["slot"] == slot)
        .unwrap_or_else(|| panic!("no slot {slot}: {document}"));
    (
        found["chosen"]["candidate"]["model"]
            .as_str()
            .unwrap_or_else(|| panic!("{slot} has no choice: {document}"))
            .to_owned(),
        found["chosen_by"].as_str().unwrap().to_owned(),
    )
}

/// Spec F09 A-F09-78, over a real release rather than the knowledge base's test build: its own
/// published release and a recorded 64 GB desktop, whose ranking puts a catalogue model first
/// in each of text, embeddings and speech to text. A model named for each slot is the plan's,
/// each `chosen_by: user`; with one slot named, the other two are the choices of the run that
/// named none; a model of another slot is a usage error.
#[test]
fn a_model_named_for_each_slot_is_planned_and_the_others_are_the_rankings() {
    let fixture = on_a_desktop(&published_release());
    let plan = |models: &[String]| plan_three_slots(&fixture, models);
    let chosen = chosen_in;

    let output = plan(&[]);
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let none = json(&output);
    let first = |slot: &str| chosen(&none, slot);
    for slot in ["text", "embeddings", "stt"] {
        assert_ne!(first(slot).1, "user", "{slot}");
    }
    // A text model the ranking did not put first.
    let text = none["slots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|one| one["slot"] == "text")
        .unwrap()["others"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|other| other["candidate"]["model"].as_str())
        .find(|model| *model != first("text").0)
        .unwrap()
        .to_owned();

    // One named for each slot: each is the plan's, chosen by the person.
    let output = plan(&[
        format!("text={text}"),
        format!("embeddings={}", first("embeddings").0),
        format!("stt={}", first("stt").0),
    ]);
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let named = json(&output);
    assert_eq!(chosen(&named, "text"), (text.clone(), "user".to_owned()));
    for slot in ["embeddings", "stt"] {
        assert_eq!(chosen(&named, slot), (first(slot).0, "user".to_owned()));
    }

    // One slot named: the other two are as in the run that named none.
    let output = plan(&[format!("embeddings={}", first("embeddings").0)]);
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let one = json(&output);
    assert_eq!(chosen(&one, "embeddings").1, "user");
    for slot in ["text", "stt"] {
        assert_eq!(chosen(&one, slot), first(slot), "{slot}");
    }

    // A model of the text slot named for the embeddings slot: refused, saying whose it is.
    let output = plan(&[format!("embeddings={text}")]);
    assert_eq!(code(&output), 2);
    let said = json(&output)["error"]["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(said.contains("text slot"), "{said}");
}

/// Spec F05 D-F05-43 (A-F05-23 in part): `--licence-use` switches a class that is off by default
/// on, for one run. Over the published release with the small tier fetched,
/// `neo-saket/vidya-kisan-2b` is a research-only candidate: named without the switch it is kept
/// out with `LICENCE_NOT_ENABLED` and the pick is refused (11); with `--licence-use
/// research-only` it is the plan, and the run's record keeps the class; a word that is no such
/// class of the release is a usage error that names the ones that are.
#[test]
fn a_class_that_is_off_by_default_is_switched_on_for_one_run() {
    let made = tempfile::tempdir().unwrap();
    let release = made.path().join("release");
    write_with_tier(
        &published_release(),
        &fire_eval::fixtures::tier_dir(),
        &release,
    )
    .unwrap();
    let fixture = on_a_desktop(&release);
    // The tier fetched as `fire kb sync --candidates` fetches it, with the release's own clock.
    let kb = fire_kb::Kb::open(&fixture.root).unwrap();
    let lock = fire_state::StateLock::acquire(&fixture.root, "test", "0").unwrap();
    kb.fetch_candidates(&lock, &fire_kb::DirSource::open(&release).unwrap())
        .unwrap();
    drop(lock);
    let named = |more: &[&str]| {
        let mut args = vec!["--json", "--model", "neo-saket/vidya-kisan-2b"];
        args.extend_from_slice(more);
        plan(&fixture, &args)
    };
    let slot = |document: &Value| document["slots"][0].clone();

    let output = named(&[]);
    assert_eq!(
        code(&output),
        11,
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let kept = slot(&json(&output))["kept_out"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|one| !one["untested"].is_null())
        .flat_map(|one| one["reasons"].as_array().unwrap().clone())
        .map(|reason| reason["code"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert!(kept.contains(&"LICENCE_NOT_ENABLED".to_owned()), "{kept:?}");

    let output = named(&["--licence-use", "research-only"]);
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let document = json(&output);
    assert_eq!(slot(&document)["chosen_by"], "user");
    assert!(!slot(&document)["chosen"]["untested"].is_null());
    let run_id = document["run_id"].as_str().unwrap();
    let record: Value = serde_json::from_slice(
        &std::fs::read(fixture.root.join("runs").join(run_id).join("run.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        record["constraints"]["licence"]["enabled"],
        serde_json::json!(["research-only"])
    );

    for word in ["use-policy", "nonsense"] {
        let output = named(&["--licence-use", word]);
        assert_eq!(code(&output), 2, "{word}");
        let said = json(&output)["error"]["message"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(said.contains("non-commercial, research-only"), "{said}");
    }
}

/// A folder line of the tier, as the knowledge base's K17 generator writes one.
fn folder_candidate(repo: &str, digest: char) -> Value {
    let file = |path: &str, bytes: u64, digest: char| serde_json::json!({ "path": path, "bytes": bytes, "sha256": digest.to_string().repeat(64) });
    let mut line = candidate_line(repo, None, 3, digest);
    line["builds"] = serde_json::json!([{
        "format": "safetensors", "quant": "BF16", "file": "model.safetensors",
        "bytes": 4_000_000_000_u64, "sha256": digest.to_string().repeat(64),
        "folder": [
            file("config.json", 1_000, '1'),
            file("model.safetensors", 4_000_000_000, digest),
            file("tokenizer.json", 7_000_000, '2')
        ]
    }]);
    line
}

/// Spec F03 D-F03-62, F09 D-F09-147 (A-F03-41, A-F09-79 in part): `fire kb sync --candidates`
/// fetches the single files' archive and the status says the folders' apart, with the command;
/// a name only the folders hold is refused saying so, and nothing is fetched. With
/// `--candidates folders` the folder line is found, planned and kept out with
/// `ENGINE_NOT_USABLE` naming its format, since no engine of the release serves it.
#[test]
fn the_folder_candidates_are_fetched_when_asked_and_kept_out_where_nothing_serves_them() {
    let lines = || {
        vec![
            candidate_line("Maker/Seven-B-GGUF", Some("Origin/Seven-B"), 5, 'a'),
            folder_candidate("Maker/Folder-B", 'f'),
        ]
    };
    let files = synced_with(lines(), &["--candidates"]);
    let status = run(&["kb", "status"], &files.root);
    let text = String::from_utf8_lossy(&status.stdout).into_owned();
    assert!(
        text.contains("candidates that are folders not fetched"),
        "{text}"
    );
    assert!(text.contains("--candidates folders"), "{text}");
    let output = plan_model(&files.root, "Maker/Folder-B", &[]);
    assert_eq!(
        code(&output),
        2,
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let said = json(&output)["error"]["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(said.contains("--candidates folders"), "{said}");

    let both = synced_with(lines(), &["--candidates", "folders"]);
    let status = run(&["kb", "status"], &both.root);
    let text = String::from_utf8_lossy(&status.stdout).into_owned();
    assert!(
        text.contains("candidates that are folders on this machine"),
        "{text}"
    );
    let output = plan_model(&both.root, "Maker/Folder-B", &[]);
    let document = json(&output);
    let kept = document["slots"][0]["kept_out"]
        .as_array()
        .unwrap()
        .iter()
        .find(|one| !one["untested"].is_null())
        .unwrap_or_else(|| panic!("the folder build is not judged: {document}"));
    let reason = kept["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .find(|reason| reason["code"] == "ENGINE_NOT_USABLE")
        .unwrap_or_else(|| panic!("{kept}"));
    assert!(
        reason["detail"].as_str().unwrap().contains("`safetensors`"),
        "{reason}"
    );
}
