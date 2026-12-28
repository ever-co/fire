// SPDX-License-Identifier: Apache-2.0
//! The catalog, the catalog judged for a machine, a run's files and a run's events, against a
//! real release and a real run (spec F12, D-F12-22, D-F12-26 … D-F12-28).
//!
//! Nothing here is written by hand. The release is the knowledge base's own compiler output, as
//! the evaluation harness carries it; it is synced through the real trust boundary; the machines
//! are profiles F02 recorded; and the run is made by the real run state machine, driven by that
//! harness with the brain that is no model. The server is then asked for what those crates
//! wrote, and **the answers are compared with the files as text**: a stored document must leave
//! the server character for character as it was stored, with only its layout removed.
//!
//! The harness holds the single-writer lock for as long as it lives, and the server is started
//! and read while it does — which is the arrangement of this milestone: one process plans and
//! holds the lock, the server reads without one.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::io::Write;
use std::path::Path;

use fire_agent::{Board, Constraints, Site};
use fire_eval::Bench;
use fire_server::documents::without_layout;
use fire_state::{RunStore, StateDir};
use fire_types::kb::Slot;
use fire_types::{Catalog, Intent, JournalRecord, KbRef, MachineProfile, Ranking, RunId};
use serde_json::Value;
use support::{admin_token, call, connect, get, quick, read_until, request, send, serve};

const INTENTS: [(&str, Intent); 5] = [
    ("fastest", Intent::Fastest),
    ("faster", Intent::Faster),
    ("balanced", Intent::Balanced),
    ("smarter", Intent::Smarter),
    ("smartest", Intent::Smartest),
];

/// A state root with the harness's release synced into it. The harness holds its lock.
fn bench(root: &Path) -> Bench {
    let release = fire_eval::fixtures::release_dir("edge-43");
    assert!(
        release.join("manifest.json").is_file(),
        "the harness's release fixture is not at {}",
        release.display()
    );
    Bench::open(&release, root).unwrap()
}

/// One of the machines the harness carries, by the name of its recorded profile.
fn machine(name: &str) -> fire_eval::fixtures::Machine {
    fire_eval::fixtures::machines(&fire_eval::fixtures::eval_dir())
        .unwrap()
        .into_iter()
        .find(|machine| machine.name == name)
        .unwrap_or_else(|| panic!("the harness carries no machine named `{name}`"))
}

/// One real run in `bench`'s state root: the real machine, the brain that is no model.
fn plan_one(bench: &Bench, machine: &fire_eval::fixtures::Machine, intent: Intent) {
    let brain = fire_brain::open(
        &fire_brain::selection::BrainSelection::none(),
        fire_brain::OpenContext::new(),
    )
    .unwrap();
    bench
        .run(
            bench.release().unwrap(),
            machine,
            intent,
            &[Slot::Text],
            brain.as_ref(),
        )
        .unwrap();
}

/// A state root with the release synced into it and one real run planned in it.
fn planned(root: &Path) -> (Bench, RunId) {
    let bench = bench(root);
    plan_one(&bench, &machine("desktop-64gb"), Intent::Balanced);
    let dir = StateDir::new(root);
    let runs = RunStore::new(&dir).list().unwrap();
    assert_eq!(runs.len(), 1, "the harness made one run");
    (bench, runs[0])
}

fn file_of(root: &Path, run_id: RunId, file: &str) -> std::path::PathBuf {
    root.join("runs").join(run_id.to_string()).join(file)
}

fn on_disk(root: &Path, run_id: RunId, file: &str) -> String {
    let path = file_of(root, run_id, file);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// What the server must send for a stored text: the text with its layout removed, and the
/// newline every body ends with. Nothing else.
fn as_served(stored: &str) -> String {
    let mut body = String::from_utf8(without_layout(stored.as_bytes())).unwrap();
    body.push('\n');
    body
}

#[test]
fn a_runs_files_are_served_character_for_character_while_its_writer_holds_the_lock() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let (bench, run_id) = planned(&root);
    let admin = admin_token(&root);

    // The harness still holds the single-writer lock; the server starts and reads all the same.
    assert!(root.join("lock.json").is_file());
    let server = serve(&root, quick());
    let port = server.port();

    // Each of the run's three documents: the file's own text, with its layout removed.
    for (address, file) in [
        ("", "run.json"),
        ("/plan", "plan.json"),
        ("/review", "review.json"),
    ] {
        let reply = get(port, &format!("/fire/v1/runs/{run_id}{address}"), &admin);
        assert_eq!(reply.status, 200, "{file}: {}", reply.body);
        let stored = on_disk(&root, run_id, file);
        assert!(stored.contains('\n'), "{file} is stored with a layout");
        assert_eq!(
            reply.body,
            as_served(&stored),
            "{file} is not served as stored"
        );
        assert_eq!(reply.json()["run_id"], run_id.to_string(), "{file}");
    }
    let run = get(port, &format!("/fire/v1/runs/{run_id}"), &admin).json();
    assert_eq!(run["state"], "REVIEW");
    let review = get(port, &format!("/fire/v1/runs/{run_id}/review"), &admin).json();
    assert!(review["outcome"].is_string());
    assert!(
        review["plan"]["approval"].is_null(),
        "nothing can approve a plan yet"
    );

    // The list is that one run's record, as stored, inside its envelope.
    let list = get(port, "/fire/v1/runs", &admin);
    assert_eq!(list.status, 200, "{}", list.body);
    let record = as_served(&on_disk(&root, run_id, "run.json"));
    assert_eq!(list.body, format!("{{\"runs\":[{}]}}\n", record.trim_end()));

    // The journal: every line as it is stored, inside its envelope.
    let journal = get(port, &format!("/fire/v1/runs/{run_id}/journal"), &admin);
    assert_eq!(journal.status, 200, "{}", journal.body);
    let stored = on_disk(&root, run_id, "journal.jsonl");
    let lines: Vec<&str> = stored.lines().collect();
    assert!(lines.len() > 3, "a run that reached review has a journal");
    assert_eq!(
        journal.body,
        format!(
            "{{\"records\":[{}],\"total\":{}}}\n",
            lines.join(","),
            lines.len()
        )
    );
    let first: JournalRecord =
        serde_json::from_value(journal.json()["records"][0].clone()).unwrap();
    assert_eq!(first.seq, 1);

    server.stop();
    drop(bench);
}

#[test]
fn numbers_that_would_not_survive_a_parser_leave_as_they_were_written() {
    // A parser and a printer do not give back the text they were given: `1e2` comes back as
    // `100.0`, `0.10` as `0.1`, a long decimal loses its tail. A stored document that went
    // through one on its way out would show the browser a different number from the one the
    // command printed. So each of a run's files is given such numbers, and must be served with
    // every one of them intact.
    const AS_WRITTEN: &str = "[1e2,0.10,1.50,12345678901234567890,0.1234567890123456789,1E+2,-0.0e0,0.30000000000000004441]";
    let reprinted: Value = serde_json::from_str(AS_WRITTEN).unwrap();
    assert_ne!(
        reprinted.to_string(),
        AS_WRITTEN,
        "the numbers must be ones a parser changes"
    );

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let (bench, run_id) = planned(&root);
    // The writer is done; the files are changed as a later writer might have written them.
    drop(bench);
    let member = format!("\"x_as_written\": {AS_WRITTEN},");
    for file in ["run.json", "plan.json", "review.json"] {
        let stored = on_disk(&root, run_id, file);
        let changed = stored.replacen('{', &format!("{{\n  {member}"), 1);
        std::fs::write(file_of(&root, run_id, file), changed).unwrap();
    }
    let journal = on_disk(&root, run_id, "journal.jsonl");
    let changed: String = journal
        .lines()
        .map(|line| line.replacen('{', &format!("{{{member}"), 1) + "\n")
        .collect();
    std::fs::write(file_of(&root, run_id, "journal.jsonl"), changed).unwrap();

    let admin = admin_token(&root);
    let server = serve(&root, quick());
    let port = server.port();
    for (address, file) in [
        ("", "run.json"),
        ("/plan", "plan.json"),
        ("/review", "review.json"),
    ] {
        let reply = get(port, &format!("/fire/v1/runs/{run_id}{address}"), &admin);
        assert_eq!(reply.status, 200, "{file}: {}", reply.body);
        assert_eq!(
            reply.body,
            as_served(&on_disk(&root, run_id, file)),
            "{file}"
        );
        assert!(
            reply
                .body
                .contains(&format!("\"x_as_written\":{AS_WRITTEN}")),
            "{file}: a number was printed again on its way out"
        );
    }
    let list = get(port, "/fire/v1/runs", &admin);
    assert!(
        list.body
            .contains(&format!("\"x_as_written\":{AS_WRITTEN}")),
        "the list"
    );
    let journal = get(port, &format!("/fire/v1/runs/{run_id}/journal"), &admin);
    assert_eq!(journal.status, 200, "{}", journal.body);
    let lines = on_disk(&root, run_id, "journal.jsonl");
    assert_eq!(
        journal
            .body
            .matches(&format!("\"x_as_written\":{AS_WRITTEN}"))
            .count(),
        lines.lines().count(),
        "a journal line was printed again on its way out"
    );
    server.stop();
}

#[test]
fn a_file_that_is_not_what_it_should_be_is_refused_and_not_served() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let (bench, run_id) = planned(&root);
    drop(bench);
    std::fs::write(
        file_of(&root, run_id, "review.json"),
        "{\"outcome\": \"planned\"",
    )
    .unwrap();
    std::fs::write(file_of(&root, run_id, "plan.json"), "[1, 2, 3]\n").unwrap();

    let admin = admin_token(&root);
    let server = serve(&root, quick());
    for address in ["/review", "/plan"] {
        let reply = get(
            server.port(),
            &format!("/fire/v1/runs/{run_id}{address}"),
            &admin,
        );
        assert_eq!(reply.status, 500, "{address}: {}", reply.body);
        assert_eq!(reply.code(), "state_unsupported");
    }
    // The run's record is still what it was.
    assert_eq!(
        get(server.port(), &format!("/fire/v1/runs/{run_id}"), &admin).status,
        200
    );
    server.stop();
}

#[test]
fn a_run_that_is_not_there_is_not_found_and_only_a_run_id_names_a_run() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let (bench, run_id) = planned(&root);
    drop(bench);
    let admin = admin_token(&root);
    let server = serve(&root, quick());
    let port = server.port();

    let other = RunId::generate();
    let lower = run_id.to_string().to_lowercase();
    for path in [
        format!("/fire/v1/runs/{other}"),
        format!("/fire/v1/runs/{other}/plan"),
        format!("/fire/v1/runs/{other}/review"),
        format!("/fire/v1/runs/{other}/journal"),
        // The same run under another spelling is another address, and there is nothing at it.
        format!("/fire/v1/runs/{lower}"),
        format!("/fire/v1/runs/{run_id}/"),
        format!("/fire/v1/runs/{run_id}/undo"),
        format!("/fire/v1/runs/{run_id}/review.json"),
        // Nothing but a run id is ever joined to the state root's path.
        "/fire/v1/runs/..".to_owned(),
        "/fire/v1/runs/..%2F..%2Fadmin.token".to_owned(),
        "/fire/v1/runs/%2e%2e/admin.token".to_owned(),
        format!("/fire/v1/runs/{run_id}/../../admin.token"),
    ] {
        let reply = get(port, &path, &admin);
        assert_eq!(reply.status, 404, "{path}: {}", reply.body);
        assert_eq!(reply.code(), "not_found");
        assert!(!reply.body.contains(&admin));
    }

    // A run is read and never changed, like every other resource; and it needs the token.
    for method in ["POST", "PUT", "PATCH", "DELETE"] {
        for tail in ["", "/plan", "/review", "/journal"] {
            let reply = call(
                method,
                port,
                &format!("/fire/v1/runs/{run_id}{tail}"),
                &admin,
                &[],
            );
            assert_eq!(reply.status, 405, "{method} {tail}");
            assert_eq!(reply.reason(), "METHOD_NOT_ALLOWED");
        }
    }
    let unauthorised = send(
        port,
        &request("GET", port, &format!("/fire/v1/runs/{run_id}/review"), &[]),
    );
    assert_eq!(unauthorised.status, 401);
    server.stop();
}

#[test]
fn the_catalog_is_what_the_store_reads_from_the_release() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let bench = bench(&root);
    let admin = admin_token(&root);
    let server = serve(&root, quick());

    let reply = get(server.port(), "/fire/v1/catalog", &admin);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let over_the_socket: Catalog = serde_json::from_str(&reply.body).unwrap();

    let release = bench.release().unwrap();
    let expected = fire_store::catalog(release.models(), release.artifacts());
    assert!(!expected.entries.is_empty(), "the release carries models");
    assert_eq!(over_the_socket, expected);
    assert_eq!(
        reply.body,
        format!("{}\n", serde_json::to_value(&expected).unwrap())
    );
    server.stop();
    drop(bench);
}

/// Saves a recorded profile where `fire probe --save` would have written it.
fn save_profile(root: &Path, profile: &MachineProfile) {
    std::fs::create_dir_all(root.join("machine")).unwrap();
    let text = serde_json::to_string_pretty(profile).unwrap();
    std::fs::write(root.join("machine").join("profile.json"), text).unwrap();
}

/// The profile the server reads back: what a second reader of that file sees.
fn saved_profile(root: &Path) -> MachineProfile {
    let text = std::fs::read_to_string(root.join("machine").join("profile.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn the_judged_catalog_is_the_one_ranking_a_run_asks_for_and_an_empty_one_is_an_answer() {
    let (mut saw_ranked, mut saw_nothing_ranked) = (false, false);
    for name in ["desktop-64gb", "laptop-4gb"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("state");
        let bench = bench(&root);
        save_profile(&root, &machine(name).profile);
        let profile = saved_profile(&root);
        let admin = admin_token(&root);
        let server = serve(&root, quick());
        let port = server.port();
        let site = Site::new(bench.release().unwrap(), &profile);

        for (word, intent) in INTENTS {
            let reply = get(
                port,
                &format!("/fire/v1/catalog/models?slot=text&intent={word}"),
                &admin,
            );
            // Whatever the estimator answered, it is an answer.
            assert_eq!(reply.status, 200, "{name} {word}: {}", reply.body);
            let expected = site.ranking(intent, Slot::Text, &Constraints::default());
            assert_eq!(
                reply.body,
                format!("{}\n", serde_json::to_value(&expected).unwrap()),
                "{name} {word}: not the ranking a run asks for"
            );
            // Every candidate is accounted for, and one that was kept out says why.
            assert!(
                expected.ranked.len() + expected.filtered.len() > 0,
                "{name} {word}"
            );
            for kept_out in &expected.filtered {
                assert!(!kept_out.reasons.is_empty(), "{name} {word}");
            }
            if expected.ranked.is_empty() {
                saw_nothing_ranked = true;
                assert_eq!(reply.json()["ranked"], serde_json::json!([]));
                assert_ne!(reply.json()["filtered"].as_array().unwrap().len(), 0);
            } else {
                saw_ranked = true;
            }
        }
        server.stop();
        drop(bench);
    }
    assert!(saw_ranked, "no intent ranked anything on either machine");
    assert!(
        saw_nothing_ranked,
        "every intent ranked something: the empty answer was not seen"
    );
}

#[test]
fn a_named_model_is_looked_up_in_the_ranking_and_changes_nothing_about_it() {
    /// A value as it comes back after being written as JSON and read again.
    fn read_back<T: serde::Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
        serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap()
    }

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let bench = bench(&root);
    save_profile(&root, &machine("desktop-64gb").profile);
    let profile = saved_profile(&root);
    let admin = admin_token(&root);
    let server = serve(&root, quick());
    let port = server.port();

    let site = Site::new(bench.release().unwrap(), &profile);
    let whole = site.ranking(Intent::Balanced, Slot::Text, &Constraints::default());
    let models: Vec<String> = site
        .catalog()
        .entries
        .iter()
        .map(|entry| entry.model.id.clone())
        .collect();
    assert_ne!(models.len(), 0, "the release carries models");
    let mut seen_best = 0;
    for model in &models {
        let reply = get(
            port,
            &format!("/fire/v1/catalog/models?slot=text&intent=balanced&model={model}"),
            &admin,
        );
        assert_eq!(reply.status, 200, "{model}: {}", reply.body);
        let answer: Ranking = serde_json::from_str(&reply.body).unwrap();

        // The two lookups a run's pick uses, over the one ranking.
        let board = Board::new(vec![whole.clone()]);
        let id = KbRef::from(model.as_str());
        let best: Vec<_> = board
            .best_of_model("text", &id)
            .cloned()
            .into_iter()
            .collect();
        let kept_out: Vec<_> = board
            .kept_out_of_model("text", &id)
            .into_iter()
            .cloned()
            .collect();
        // The answer was read back out of text, and a number read out of text can differ from
        // the one that was written in its last digit. So what is expected is read back the same
        // way before the two are compared: equal then means the server wrote the same text.
        assert_eq!(answer.ranked, read_back(&best), "{model}");
        assert_eq!(answer.filtered, read_back(&kept_out), "{model}");
        seen_best += answer.ranked.len();
        for candidate in &answer.ranked {
            assert_eq!(candidate.candidate.model, id);
        }
    }
    assert!(
        seen_best > 0,
        "no model of the release has a file that ranks on this machine"
    );

    // A model the release does not hold is not an empty answer: it is not there.
    let unknown = get(
        port,
        "/fire/v1/catalog/models?slot=text&intent=balanced&model=no-such-model",
        &admin,
    );
    assert_eq!(unknown.status, 404, "{}", unknown.body);
    assert_eq!(unknown.code(), "not_found");
    assert_eq!(unknown.reason(), "MODEL_NOT_IN_CATALOG");
    assert!(
        !unknown.body.contains("no-such-model"),
        "the refusal repeats what was sent"
    );

    // A query that is not a slot, an intent and perhaps a model is one refusal.
    for query in [
        "",
        "?",
        "?slot=text",
        "?intent=balanced",
        "?slot=text&intent=quickest",
        "?slot=text&intent=balanced&intent=fastest",
        "?slot=text&intent=balanced&verbose=1",
        "?slot=text&intent=balanced&model=..%2F..%2Fadmin.token",
    ] {
        let reply = get(port, &format!("/fire/v1/catalog/models{query}"), &admin);
        assert_eq!(reply.status, 400, "{query}: {}", reply.body);
        assert_eq!(reply.reason(), "QUERY_INVALID", "{query}");
    }
    // It is read-only and needs the token, like everything else.
    let path = "/fire/v1/catalog/models?slot=text&intent=balanced";
    assert_eq!(call("POST", port, path, &admin, &[]).status, 405);
    assert_eq!(send(port, &request("GET", port, path, &[])).status, 401);
    server.stop();
    drop(bench);
}

#[test]
fn without_a_saved_profile_the_catalog_is_judged_for_a_fast_probe_and_before_a_sync_it_is_refused()
{
    let root = support::state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();
    let path = "/fire/v1/catalog/models?slot=text&intent=balanced";

    // No release: the knowledge base's own refusal, as for the catalog itself.
    for address in [path, "/fire/v1/catalog"] {
        let reply = get(port, address, &admin);
        assert_eq!(reply.status, 409, "{address}: {}", reply.body);
        assert_eq!(reply.code(), "kb_not_synced");
    }
    // And a state root with no run has an empty list, which is an answer and not a refusal.
    let runs = get(port, "/fire/v1/runs", &admin);
    assert_eq!(runs.status, 200);
    assert_eq!(runs.body, "{\"runs\":[]}\n");

    // A release and no saved profile: this machine, probed now, without measuring.
    support::sync_knowledge_base(root.path());
    let reply = get(port, path, &admin);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let ranking: Ranking = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(ranking.intent, Intent::Balanced);
    assert_eq!(ranking.slot, Slot::Text);
    assert!(
        !root.path().join("machine").exists(),
        "judging saved nothing"
    );
    server.stop();
}

/// Opens the event stream and returns the connection once `hello` has arrived.
fn open_stream(port: u16, token: &str) -> std::net::TcpStream {
    let mut stream = connect(port);
    let bearer = format!("Bearer {token}");
    stream
        .write_all(&request(
            "GET",
            port,
            "/fire/v1/events",
            &[("Authorization", &bearer)],
        ))
        .unwrap();
    let opened = read_until(&mut stream, "event: hello\n");
    assert!(opened.starts_with("HTTP/1.1 200 OK\r\n"), "{opened}");
    let _ = read_until(&mut stream, "\n\n");
    stream
}

#[test]
fn a_run_made_while_the_server_runs_is_told_on_the_stream_as_its_journal_reads() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let bench = bench(&root);
    // A run from before the stream was opened: its events are not replayed.
    plan_one(&bench, &machine("desktop-64gb"), Intent::Fastest);
    let admin = admin_token(&root);
    let server = serve(&root, quick());
    let mut stream = open_stream(server.port(), &admin);

    // The writer, which holds the lock, makes a run; the server reads its journal as it grows.
    plan_one(&bench, &machine("desktop-64gb"), Intent::Balanced);
    let told = read_until(&mut stream, "event: review_ready\n") + &read_until(&mut stream, "\n\n");

    let dir = StateDir::new(&root);
    let store = RunStore::new(&dir);
    let runs = store.list().unwrap();
    assert_eq!(runs.len(), 2);
    let (records, _) = store.open(runs[1]).unwrap().read_journal().unwrap();
    // The one projection from a journal line to an event, applied to the journal on disk.
    let expected = fire_agent::events::of_journal(&records);
    assert!(
        expected.len() >= 3,
        "a run to its review tells more than {}",
        expected.len()
    );
    assert_eq!(expected.last().unwrap().what.name(), "review_ready");

    // Not one of the run's events, and either may fall between them: the status and the
    // services, told whole whenever the once-a-second look finds them changed (AR-F12-F14-3) —
    // as it does when it looks while the writer holds the lock. They take ids from the same
    // count, so the run's events have rising ids, not always consecutive ones.
    let frames: Vec<&str> = told
        .split("\n\n")
        .filter(|frame| !frame.is_empty() && !frame.starts_with(':'))
        .filter(|frame| {
            let name = frame
                .lines()
                .find_map(|line| line.strip_prefix("event: "))
                .unwrap_or_default();
            !matches!(name, "status" | "services")
        })
        .collect();
    assert_eq!(frames.len(), expected.len(), "{told}");
    let mut last = 0_u64;
    for (frame, event) in frames.iter().zip(&expected) {
        let (id, rest) = frame
            .strip_prefix("id: ")
            .and_then(|frame| frame.split_once('\n'))
            .unwrap_or_else(|| panic!("a run's event without an id: {frame}\n{told}"));
        let id: u64 = id.parse().unwrap();
        assert!(id > last, "ids do not rise: {told}");
        last = id;
        // The server's framing, the event's own name, and the event as it serialises: nothing
        // added, nothing left out.
        assert_eq!(
            rest,
            format!(
                "event: {}\ndata: {}",
                event.what.name(),
                serde_json::to_string(event).unwrap()
            )
        );
        assert_eq!(
            event.run_id, runs[1],
            "an event of the earlier run was replayed"
        );
    }
    // Nothing a brain was sent or wrote is on the stream: an event is ids, codes and states.
    for word in ["prompt", "digest", "why", "query", "text\":"] {
        assert!(!told.contains(word), "the stream carries `{word}`");
    }
    server.stop();
    drop(bench);
}

#[test]
fn the_class_is_the_knowledge_bases_judgement_of_the_machine_the_catalog_is_judged_for() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let bench = bench(&root);
    let admin = admin_token(&root);
    let server = serve(&root, quick());
    let port = server.port();
    let kb = fire_kb::Kb::open(&root).unwrap();

    // No saved profile: this machine, probed now without measuring, and the document says so.
    let probed = get(port, "/fire/v1/machine/class", &admin);
    assert_eq!(probed.status, 200, "{}", probed.body);
    assert_eq!(
        probed.json()["profile"],
        serde_json::json!({ "probed": { "depth": "fast" } })
    );
    assert_eq!(probed.json()["release"], kb.release().unwrap().release());

    // A saved profile: the class of that machine, by the one function the command calls, with
    // the release it was derived from and where the profile came from.
    save_profile(&root, &machine("desktop-64gb").profile);
    let profile = saved_profile(&root);
    let reply = get(port, "/fire/v1/machine/class", &admin);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let source = fire_server::documents::ProfileSource::File {
        path: root
            .join("machine")
            .join("profile.json")
            .display()
            .to_string(),
        captured_at: profile.captured_at.to_string(),
    };
    let expected = fire_server::documents::class::class_of(&kb, &profile, source).unwrap();
    assert_eq!(
        reply.body,
        format!("{}\n", serde_json::to_value(&expected).unwrap())
    );
    assert!(
        expected.hardware_class.is_some(),
        "the release's rules claim this machine"
    );

    // It is the class a plan for that profile is made with.
    let site = Site::new(bench.release().unwrap(), &profile);
    assert_eq!(
        site.summary()
            .and_then(|summary| summary.hardware_class.clone()),
        expected.hardware_class
    );
    server.stop();
    drop(bench);
}
