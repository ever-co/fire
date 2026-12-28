// SPDX-License-Identifier: Apache-2.0
//! What a tuning of a choice can vary, read from the release's tuning article (spec F06,
//! D-F06-105, D-F06-106; A-F06-64).
//!
//! The release is the knowledge base's own, compiled and copied into `crates/fire-types/tests/kb/`
//! (never written by hand); this test adds to it, in memory, the knobs and parameters the
//! knowledge base has not stated yet, each named for what it shows. The knob names are the
//! test's own: nothing in Fire knows them. The machine is a written profile of the evaluation set,
//! **no evidence about hardware**.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use fire_agent::validate::Constraints;
use fire_agent::{Chosen, Knowledge, Serving, Site};
use fire_kb::Release;
use fire_kb::test_support::BundleBuilder;
use fire_types::action::ParamValue;
use fire_types::kb::{BundleManifest, Slot};
use fire_types::tuning::Answer;
use fire_types::{Intent, MachineProfile};
use serde_json::{Value, json};

/// The release fixture this test reads.
const RELEASE: &str = "edge-368";

/// What the release names that this test needs, read from it rather than written here: the
/// tuning article, its engine, the knob it varies today, and a file a definition's proof sends.
struct Named {
    article: String,
    engine: String,
    knob: String,
    proof: String,
}

fn named(documents: &BTreeMap<String, Value>) -> Named {
    let article = documents["articles.json"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["meta"]["type"] == "tuning")
        .expect("the release has a tuning article");
    let engine = article["meta"]["engine"].as_str().unwrap().to_owned();
    let proof = documents["services.json"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["engine"] == json!(engine))
        .find_map(|item| item["service"]["proof"][0]["http"]["body_ref"].as_str())
        .expect("a definition of the engine sends a file as its proof")
        .to_owned();
    Named {
        article: article["meta"]["id"].as_str().unwrap().to_owned(),
        knob: article["meta"]["knobs"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned(),
        engine,
        proof,
    }
}

fn read_documents() -> BTreeMap<String, Value> {
    let dir = root()
        .join("crates/fire-types/tests/kb")
        .join(RELEASE)
        .join("index");
    let mut documents = BTreeMap::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|kind| kind == "json") {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            documents.insert(
                name,
                serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap(),
            );
        }
    }
    documents
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn bundle_files(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) if text.starts_with("files/") => out.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| bundle_files(item, out)),
        Value::Object(fields) => fields.values().for_each(|item| bundle_files(item, out)),
        _ => {}
    }
}

/// The release with its index files edited by `edit` (file name → document).
fn release(edit: &dyn Fn(&mut BTreeMap<String, Value>, &Named)) -> (Arc<Release>, Named) {
    let mut documents = read_documents();
    let names = named(&documents);
    edit(&mut documents, &names);
    let mut files = BTreeMap::new();
    let mut carried = Vec::new();
    for (name, document) in &documents {
        bundle_files(document, &mut carried);
        files.insert(
            format!("index/{name}"),
            serde_json::to_vec(document).unwrap(),
        );
    }
    for path in carried {
        files.insert(path, b"{}".to_vec());
    }
    let bundle = BundleBuilder::new().build();
    let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    (
        Release::load(manifest, bundle.manifest_sha256, &files).unwrap(),
        names,
    )
}

fn machine() -> MachineProfile {
    serde_json::from_slice(
        &std::fs::read(root().join("crates/fire-eval/fixtures/eval/profiles/desktop-16gb.json"))
            .unwrap(),
    )
    .unwrap()
}

/// Every parameter this test's knobs vary, added to the serve recipe with a default and to the
/// service definition's arguments, as the knowledge base's R-F06-5 would.
const PARAMS: [&str; 7] = [
    "batch",
    "cache",
    "unchecked",
    "elsewhere",
    "strange",
    "unweighed",
    "fewer",
];

fn with_parameters(documents: &mut BTreeMap<String, Value>, names: &Named) {
    let recipes = documents.get_mut("recipes.json").unwrap();
    for item in recipes["items"].as_array_mut().unwrap() {
        // The recipe whose parameter the knob of today is.
        if item["recipe"]["subject"] != json!(names.engine)
            || item["recipe"]["params"].get(&names.knob).is_none()
        {
            continue;
        }
        let params = item["recipe"]["params"].as_object_mut().unwrap();
        for name in PARAMS {
            let param = if name == "cache" {
                json!({ "type": "enum", "values": ["f16", "q8_0", "q4_0"], "default": "f16",
                        "from": "user", "describe": "The cache's number type." })
            } else {
                json!({ "type": "int", "range": { "min": 1, "max": 65536 }, "default": 512,
                        "from": "user", "describe": "A setting of the test's own." })
            };
            params.insert(name.to_owned(), param);
        }
    }
    let services = documents.get_mut("services.json").unwrap();
    for item in services["items"].as_array_mut().unwrap() {
        if item["engine"] != json!(names.engine) {
            continue;
        }
        let args = item["service"]["exec"]["args"].as_array_mut().unwrap();
        for name in PARAMS {
            args.extend([json!(format!("--{name}")), json!(format!("{{{name}}}"))]);
        }
    }
}

/// The tuning article with `knobs` in place of its own and `order` as its order.
fn with_knobs(documents: &mut BTreeMap<String, Value>, order: &[&str], knobs: &[Value]) {
    let articles = documents.get_mut("articles.json").unwrap();
    for item in articles["items"].as_array_mut().unwrap() {
        if item["meta"]["type"] == "tuning" {
            item["meta"]["order"] = json!(order);
            item["meta"]["knobs"] = json!(knobs);
        }
    }
}

fn space((release, names): &(Arc<Release>, Named)) -> fire_agent::TuningSpace {
    let profile = machine();
    let site = Site::new(release, &profile);
    let ranking = site.ranking(Intent::Fastest, Slot::Text, &Constraints::default());
    // The best candidate the tuning article's engine serves.
    let first = ranking
        .ranked
        .iter()
        .find(|ranked| ranked.candidate.engine.as_str() == names.engine)
        .unwrap_or_else(|| panic!("nothing ranked on the engine: {:?}", ranking.filtered))
        .clone();
    site.tuning_of(
        &Serving::of("text", &first),
        &Chosen::of(&first, Intent::Fastest),
    )
}

fn knob(id: &str, more: &Value) -> Value {
    let mut knob = json!({ "id": id, "basis": "proposal", "note": "The test's own." });
    for (field, value) in more.as_object().unwrap() {
        knob[field] = value.clone();
    }
    knob
}

fn check(names: &Named) -> Value {
    json!([{ "http": { "method": "POST", "path": "/v1/chat/completions", "body_ref": names.proof },
             "expect": { "status": 200 }, "timeout_s": 60 }])
}

#[test]
fn the_article_as_the_release_states_it_gives_the_space_it_gave() {
    // No edit: the one knob, `threads`, read as before — the plan's own count first.
    let read = release(&|_, _| {});
    let space = space(&read);
    assert_eq!(space.article.as_ref().unwrap().as_str(), read.1.article);
    let names: Vec<&str> = space.knobs.iter().map(|knob| knob.name.as_str()).collect();
    assert_eq!(names, [read.1.knob.as_str()]);
    let threads = &space.knobs[0];
    assert_eq!(
        threads.answer,
        Answer::Same,
        "a knob that says nothing is `same`"
    );
    assert!(threads.memory.is_empty() && threads.check.is_empty());
    assert!(space.left_out.is_empty() && space.dropped.is_empty());
}

#[test]
fn every_field_is_read_and_every_knob_left_out_says_why() {
    let read = release(&|documents, names| {
        with_parameters(documents, names);
        with_knobs(
            documents,
            &["cache", &names.knob, "batch"],
            &[
                knob(
                    &names.knob,
                    &json!({ "values_from": "profile.thread_options" }),
                ),
                // Changes memory, the answer stays: a value without a factor is dropped.
                knob(
                    "batch",
                    &json!({
                        "values": [1024, 256, 2048], "answer": "same",
                        "memory": [{ "term": "buffers.scratch",
                                     "by_value": { "512": 1.0, "1024": 2.0, "256": 0.5 } }]
                    }),
                ),
                // May change the answer, with a check: tried after every `same` knob.
                knob(
                    "cache",
                    &json!({
                        "values": ["q8_0", "q4_0"], "answer": "may_change", "check": check(names),
                        "memory": [{ "term": "kv",
                                     "by_value": { "f16": 2.0, "q8_0": 1.0625, "q4_0": 0.5625 } }]
                    }),
                ),
                knob(
                    "unchecked",
                    &json!({ "values": [256], "answer": "may_change" }),
                ),
                // Asked only for another intent than the plan's.
                knob(
                    "elsewhere",
                    &json!({ "values": [256], "when": { "fact": "plan.intent", "eq": "smartest" } }),
                ),
                // A field this build does not read.
                knob("strange", &json!({ "values": [256], "moves": "experts" })),
                // Memory whose base has no factor.
                knob(
                    "unweighed",
                    &json!({ "values": [256],
                             "memory": [{ "term": "kv", "by_value": { "256": 1.0 } }] }),
                ),
                // `memory: none`, and a `when` that holds on this machine's plan.
                knob(
                    "fewer",
                    &json!({ "values": [256], "memory": "none", "answer": "same",
                             "when": { "fact": "plan.intent", "eq": "fastest" } }),
                ),
                // A knob that is no parameter is left out for that first, whatever it states.
                knob("nowhere", &json!({ "values": [1], "moves": "experts" })),
            ],
        );
    });
    let space = space(&read);
    let names: Vec<&str> = space.knobs.iter().map(|knob| knob.name.as_str()).collect();
    // Every `same` knob before every `may_change` one, each group in the article's order.
    assert_eq!(names, [read.1.knob.as_str(), "batch", "fewer", "cache"]);
    let of = |name: &str| space.knobs.iter().find(|knob| knob.name == name).unwrap();

    // A parameter with only a default has it as its base.
    let batch = of("batch");
    assert_eq!(
        batch.values,
        [
            ParamValue::Int(512),
            ParamValue::Int(1024),
            ParamValue::Int(256)
        ]
    );
    assert_eq!(batch.memory.len(), 1);
    assert_eq!(batch.memory[0].term, "buffers.scratch");
    assert_eq!(space.dropped, [("batch".to_owned(), json!(2048))]);

    let cache = of("cache");
    assert_eq!(cache.answer, Answer::MayChange);
    assert_eq!(cache.check.len(), 1);
    assert_eq!(
        cache.check[0].http.body_ref.as_deref(),
        Some(read.1.proof.as_str())
    );
    assert_eq!(cache.values[0], ParamValue::Enum("f16".to_owned()));
    assert_eq!(of("fewer").memory, []);

    let left_out: BTreeMap<&str, &str> = space
        .left_out
        .iter()
        .map(|(knob, code)| (knob.as_str(), code.as_str()))
        .collect();
    assert_eq!(
        left_out,
        [
            ("elsewhere", "NOT_APPLICABLE"),
            ("nowhere", "NOT_A_PARAMETER"),
            ("strange", "KNOB_NOT_UNDERSTOOD"),
            ("unchecked", "ANSWER_NOT_CHECKED"),
            ("unweighed", "MEMORY_NOT_PLANNED"),
        ]
        .into()
    );

    // The space's digest changes with what it tries, and only with that.
    let digest = space.digest(Some(3.0));
    assert_eq!(digest.len(), 64);
    assert_eq!(digest, space.digest(Some(3.0)));
    assert_ne!(digest, space.digest(Some(5.0)));
    let mut fewer_values = space.clone();
    fewer_values.knobs[1].values.pop();
    assert_ne!(digest, fewer_values.digest(Some(3.0)));
}

#[test]
fn a_check_whose_body_the_release_does_not_carry_cannot_be_asked() {
    let read = release(&|documents, names| {
        with_parameters(documents, names);
        with_knobs(
            documents,
            &["cache"],
            &[knob(
                "cache",
                &json!({
                    "values": ["q8_0"], "answer": "may_change",
                    // Not under `files/`: this test's release carries every path named there.
                    "check": [{ "http": { "method": "POST", "path": "/v1/chat/completions",
                                          "body_ref": "proof/nowhere.json" },
                                "expect": { "status": 200 }, "timeout_s": 60 }]
                }),
            )],
        );
    });
    let space = space(&read);
    assert_eq!(space.knobs, []);
    assert_eq!(
        space.left_out,
        [("cache".to_owned(), "KNOB_NOT_UNDERSTOOD".to_owned())]
    );
}
